//! Case management with strict IO ownership isolation and system-managed output directories
//! (FR-2.1 .. FR-2.4, FR-12.6).

use std::fs;
use std::path::Path;

use once_cell::sync::Lazy;
use regex::Regex;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::audit::{event_types, AuditEventInput, AuditService};
use crate::contracts::{CaseStatus, CaseSummary, CreateCaseInput, FolderScanResult, UserRole};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::evidence::EvidenceScanner;
use crate::integrity::{display_clean_path, is_inside_excluded_output_dir};

static CRIME_NUMBER_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[A-Za-z0-9/\-\.\s]{3,80}$").expect("valid crime number regex"));

pub(crate) struct ActorRecord {
    pub id: Uuid,
    pub username: String,
    pub role: UserRole,
}

pub(crate) async fn require_io_owner_actor(
    pool: &PgPool,
    owner_user_id: Uuid,
    action_name: &str,
) -> AppResult<ActorRecord> {
    let row = sqlx::query("SELECT id, username, role, is_active FROM users WHERE id = $1")
        .bind(owner_user_id)
        .fetch_optional(pool)
        .await?;

    let Some(row) = row else {
        return Err(AppError::new(
            ErrorCode::AuthUnauthenticated,
            "User account not found.",
        ));
    };

    let username: String = row.try_get("username")?;
    let role_str: String = row.try_get("role")?;
    let is_active: bool = row.try_get("is_active")?;
    let role = UserRole::from_db_str(&role_str).ok_or_else(|| {
        AppError::new(
            ErrorCode::DatabaseError,
            format!("Invalid role in database: {role_str}"),
        )
    })?;

    if !is_active {
        return Err(AppError::new(
            ErrorCode::AuthUnauthenticated,
            "User account is disabled.",
        ));
    }

    if role != UserRole::Io {
        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::AUTH_DENIED, &username)
                .with_user(owner_user_id, role)
                .with_details(serde_json::json!({
                    "action": action_name,
                    "requiredRole": "IO",
                    "actualRole": role.as_db_str()
                })),
        )
        .await?;
        return Err(AppError::forbidden_role(action_name));
    }

    Ok(ActorRecord {
        id: owner_user_id,
        username,
        role,
    })
}

/// Validates a crime number against Contract #10 (`^[A-Za-z0-9/\-\.\s]{3,80}$`).
pub fn validate_crime_number(crime_number: &str) -> AppResult<String> {
    let trimmed = crime_number.trim();
    if !CRIME_NUMBER_REGEX.is_match(trimmed) {
        return Err(AppError::validation(
            "crimeNumber",
            "Crime number must be 3-80 characters using letters, digits, spaces, '/', '-', or '.'.",
        ));
    }
    Ok(trimmed.to_string())
}

pub struct CaseService;

impl CaseService {
    /// Lists all cases owned strictly by `owner_user_id`, including evidence, parsed,
    /// and same-officer cross-case indicator link counts.
    pub async fn list_cases(pool: &PgPool, owner_user_id: Uuid) -> AppResult<Vec<CaseSummary>> {
        let _actor = require_io_owner_actor(pool, owner_user_id, "case:list").await?;

        let rows = sqlx::query(
            r#"
            SELECT
                c.id,
                c.owner_user_id,
                c.crime_number,
                c.incident_date,
                c.police_station,
                c.district,
                c.description,
                c.status,
                c.evidence_folder_path,
                c.output_folder_path,
                c.last_activity_at,
                c.created_at,
                (SELECT COUNT(*) FROM evidence_files ef WHERE ef.case_id = c.id) AS evidence_count,
                (SELECT COUNT(*) FROM evidence_files ef WHERE ef.case_id = c.id AND ef.status IN ('PARSED', 'OCR_DONE')) AS parsed_count,
                (
                    SELECT COUNT(DISTINCT (ci1.indicator_type, ci1.normalized_value))
                    FROM case_indicators ci1
                    JOIN case_indicators ci2
                      ON ci1.owner_user_id = ci2.owner_user_id
                     AND ci1.indicator_type = ci2.indicator_type
                     AND ci1.normalized_value = ci2.normalized_value
                     AND ci1.case_id <> ci2.case_id
                    WHERE ci1.case_id = c.id
                      AND ci1.owner_user_id = c.owner_user_id
                ) AS cross_case_link_count
            FROM cases c
            WHERE c.owner_user_id = $1
            ORDER BY c.last_activity_at DESC, c.created_at DESC
            "#,
        )
        .bind(owner_user_id)
        .fetch_all(pool)
        .await?;

        let mut cases = Vec::with_capacity(rows.len());
        for row in rows {
            cases.push(map_case_summary(&row)?);
        }
        Ok(cases)
    }

    /// Creates a new case owned by `owner_user_id`, provisions a dedicated system-managed
    /// `output_folder_path` under `runtime_output_root`, and leaves `evidence_folder_path = NULL`
    /// per FR-2.2.
    pub async fn create_case(
        pool: &PgPool,
        owner_user_id: Uuid,
        input: CreateCaseInput,
        runtime_output_root: &Path,
    ) -> AppResult<CaseSummary> {
        let actor = require_io_owner_actor(pool, owner_user_id, "case:create").await?;

        let crime_number = validate_crime_number(&input.crime_number)?;
        let police_station = input.police_station.trim();
        if police_station.is_empty() {
            return Err(AppError::validation(
                "policeStation",
                "Police station is required.",
            ));
        }
        let district = input.district.trim();
        if district.is_empty() {
            return Err(AppError::validation("district", "District is required."));
        }
        let description = input.description.trim();
        if description.is_empty() {
            return Err(AppError::validation(
                "description",
                "Case description is required.",
            ));
        }

        let case_id = Uuid::new_v4();
        let output_dir = runtime_output_root
            .join("case_outputs")
            .join(case_id.to_string());
        fs::create_dir_all(&output_dir)?;

        let canonical_output = std::fs::canonicalize(&output_dir).unwrap_or(output_dir);
        let output_folder_path = display_clean_path(&canonical_output);

        let insert_res = sqlx::query(
            r#"
            INSERT INTO cases (
                id, owner_user_id, crime_number, incident_date, police_station,
                district, description, status, evidence_folder_path, output_folder_path
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, 'OPEN', NULL, $8)
            RETURNING id, owner_user_id, crime_number, incident_date, police_station,
                      district, description, status, evidence_folder_path, output_folder_path,
                      last_activity_at, created_at
            "#,
        )
        .bind(case_id)
        .bind(owner_user_id)
        .bind(&crime_number)
        .bind(input.incident_date)
        .bind(police_station)
        .bind(district)
        .bind(description)
        .bind(&output_folder_path)
        .fetch_one(pool)
        .await;

        let row = match insert_res {
            Ok(r) => r,
            Err(err) => {
                // Clean up newly created empty output directory on DB conflict/failure.
                let _ = fs::remove_dir(&canonical_output);
                if let sqlx::Error::Database(ref db_err) = err {
                    if db_err.code().as_deref() == Some("23505") {
                        return Err(AppError::new(
                            ErrorCode::Conflict,
                            format!("A case with crime number '{crime_number}' already exists for this officer."),
                        )
                        .with_field("crimeNumber"));
                    }
                }
                return Err(AppError::from(err));
            }
        };

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::CASE_CREATE, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "crimeNumber": crime_number,
                    "policeStation": police_station,
                    "district": district,
                    "outputFolderPath": output_folder_path
                })),
        )
        .await?;

        Ok(CaseSummary {
            id: row.try_get("id")?,
            owner_user_id: row.try_get("owner_user_id")?,
            crime_number: row.try_get("crime_number")?,
            incident_date: row.try_get("incident_date")?,
            police_station: row.try_get("police_station")?,
            district: row.try_get("district")?,
            description: row.try_get("description")?,
            status: CaseStatus::Open,
            evidence_folder_path: row.try_get("evidence_folder_path")?,
            output_folder_path: row.try_get("output_folder_path")?,
            evidence_count: 0,
            parsed_count: 0,
            cross_case_link_count: 0,
            last_activity_at: row.try_get("last_activity_at")?,
            created_at: row.try_get("created_at")?,
        })
    }

    /// Retrieves a single case while strictly enforcing officer ownership isolation.
    /// Another Investigating Officer cannot view or open another officer's case.
    pub async fn get_case(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
    ) -> AppResult<CaseSummary> {
        let actor = require_io_owner_actor(pool, owner_user_id, "case:open").await?;
        let summary = fetch_owned_case_or_deny(pool, &actor, case_id, "case:open").await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::CASE_ACCESS, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({ "operation": "get_case" })),
        )
        .await?;

        Ok(summary)
    }

    /// Updates a case's lifecycle status (`OPEN`, `IN_PROGRESS`, `UNDER_REVIEW`, `CLOSED`)
    /// after verifying case ownership.
    pub async fn update_case_status(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
        status: CaseStatus,
    ) -> AppResult<CaseSummary> {
        let actor = require_io_owner_actor(pool, owner_user_id, "case:open").await?;
        let _existing = fetch_owned_case_or_deny(pool, &actor, case_id, "case:open").await?;

        sqlx::query(
            r#"
            UPDATE cases
            SET status = $1, updated_at = NOW(), last_activity_at = NOW()
            WHERE id = $2 AND owner_user_id = $3
            "#,
        )
        .bind(status.as_db_str())
        .bind(case_id)
        .bind(owner_user_id)
        .execute(pool)
        .await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::CASE_ACCESS, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "operation": "update_case_status",
                    "status": status.as_db_str()
                })),
        )
        .await?;

        fetch_owned_case_or_deny(pool, &actor, case_id, "case:open").await
    }

    /// Assigns an existing local directory as the read-only evidence folder for a case,
    /// rejecting any folder that equals or lies inside `output_folder_path` (FR-12.6),
    /// logs `FOLDER_ASSIGN`, and immediately triggers a strictly read-only evidence scan.
    pub async fn assign_evidence_folder(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
        folder_path: &Path,
    ) -> AppResult<FolderScanResult> {
        let actor = require_io_owner_actor(pool, owner_user_id, "case:assign_folder").await?;
        let case = fetch_owned_case_or_deny(pool, &actor, case_id, "case:assign_folder").await?;

        if !folder_path.exists() || !folder_path.is_dir() {
            return Err(AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                format!(
                    "Evidence folder does not exist or is not a directory: {}",
                    display_clean_path(folder_path)
                ),
            ));
        }

        let output_dir = Path::new(&case.output_folder_path);
        if is_inside_excluded_output_dir(folder_path, output_dir) {
            return Err(AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                "Evidence folder cannot be the same as or inside the case output folder (FR-12.6).",
            ));
        }

        let canonical_folder = std::fs::canonicalize(folder_path).map_err(|err| {
            AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                format!(
                    "Failed to resolve evidence folder '{}': {err}",
                    display_clean_path(folder_path)
                ),
            )
        })?;
        let clean_folder = display_clean_path(&canonical_folder);

        sqlx::query(
            r#"
            UPDATE cases
            SET evidence_folder_path = $1, updated_at = NOW(), last_activity_at = NOW()
            WHERE id = $2 AND owner_user_id = $3
            "#,
        )
        .bind(&clean_folder)
        .bind(case_id)
        .bind(owner_user_id)
        .execute(pool)
        .await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::FOLDER_ASSIGN, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_source_file_ref(&clean_folder)
                .with_details(serde_json::json!({
                    "evidenceFolderPath": clean_folder
                })),
        )
        .await?;

        EvidenceScanner::scan_case_folder(pool, owner_user_id, case_id).await
    }
}

pub(crate) async fn fetch_owned_case_or_deny(
    pool: &PgPool,
    actor: &ActorRecord,
    case_id: Uuid,
    action_name: &str,
) -> AppResult<CaseSummary> {
    let row = sqlx::query(
        r#"
        SELECT
            c.id,
            c.owner_user_id,
            c.crime_number,
            c.incident_date,
            c.police_station,
            c.district,
            c.description,
            c.status,
            c.evidence_folder_path,
            c.output_folder_path,
            c.last_activity_at,
            c.created_at,
            (SELECT COUNT(*) FROM evidence_files ef WHERE ef.case_id = c.id) AS evidence_count,
            (SELECT COUNT(*) FROM evidence_files ef WHERE ef.case_id = c.id AND ef.status IN ('PARSED', 'OCR_DONE')) AS parsed_count,
            (
                SELECT COUNT(DISTINCT (ci1.indicator_type, ci1.normalized_value))
                FROM case_indicators ci1
                JOIN case_indicators ci2
                  ON ci1.owner_user_id = ci2.owner_user_id
                 AND ci1.indicator_type = ci2.indicator_type
                 AND ci1.normalized_value = ci2.normalized_value
                 AND ci1.case_id <> ci2.case_id
                WHERE ci1.case_id = c.id
                  AND ci1.owner_user_id = c.owner_user_id
            ) AS cross_case_link_count
        FROM cases c
        WHERE c.id = $1 AND c.owner_user_id = $2
        "#,
    )
    .bind(case_id)
    .bind(actor.id)
    .fetch_optional(pool)
    .await?;

    if let Some(r) = row {
        return map_case_summary(&r);
    }

    // Record cross-officer access attempts in the audit log without revealing existence to caller.
    let exists_for_other: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM cases WHERE id = $1)")
            .bind(case_id)
            .fetch_one(pool)
            .await?;

    if exists_for_other {
        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::AUTH_DENIED, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "action": action_name,
                    "reason": "case_ownership_isolation_violation"
                })),
        )
        .await?;
    }

    Err(AppError::new(
        ErrorCode::NotFound,
        "Case not found or access denied.",
    ))
}

fn map_case_summary(row: &sqlx::postgres::PgRow) -> AppResult<CaseSummary> {
    let status_str: String = row.try_get("status")?;
    let status = CaseStatus::from_db_str(&status_str).ok_or_else(|| {
        AppError::new(
            ErrorCode::DatabaseError,
            format!("Invalid case status in database: {status_str}"),
        )
    })?;

    Ok(CaseSummary {
        id: row.try_get("id")?,
        owner_user_id: row.try_get("owner_user_id")?,
        crime_number: row.try_get("crime_number")?,
        incident_date: row.try_get("incident_date")?,
        police_station: row.try_get("police_station")?,
        district: row.try_get("district")?,
        description: row.try_get("description")?,
        status,
        evidence_folder_path: row.try_get("evidence_folder_path")?,
        output_folder_path: row.try_get("output_folder_path")?,
        evidence_count: row.try_get("evidence_count")?,
        parsed_count: row.try_get("parsed_count")?,
        cross_case_link_count: row.try_get("cross_case_link_count")?,
        last_activity_at: row.try_get("last_activity_at")?,
        created_at: row.try_get("created_at")?,
    })
}
