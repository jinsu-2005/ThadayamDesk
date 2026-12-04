//! Append-only, tamper-evident SHA-256 hash-chained audit trail service
//! (FR-13.1 .. FR-13.3, FR-15.6, FR-15.9).

pub mod anonymise;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::contracts::{
    AnonymisedExportResult, AuditEventRecord, AuditExportResult, AuditQueryFilter, UserAccount,
    UserRole,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::integrity::{compute_bytes_sha256, compute_file_sha256_readonly, display_clean_path};

pub const GENESIS_ENTRY_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

const AUDIT_CHAIN_ADVISORY_LOCK_KEY: i64 = 7_741_001;

pub mod event_types {
    pub const LOGIN: &str = "LOGIN";
    pub const LOGIN_FAILED: &str = "LOGIN_FAILED";
    pub const LOGOUT: &str = "LOGOUT";
    pub const LOCK: &str = "LOCK";
    pub const UNLOCK: &str = "UNLOCK";
    pub const CASE_CREATE: &str = "CASE_CREATE";
    pub const CASE_ACCESS: &str = "CASE_ACCESS";
    pub const FOLDER_ASSIGN: &str = "FOLDER_ASSIGN";
    pub const FILE_SCAN: &str = "FILE_SCAN";
    pub const FILE_PARSE: &str = "FILE_PARSE";
    pub const OCR_RUN: &str = "OCR_RUN";
    pub const ANALYSIS_QUERY: &str = "ANALYSIS_QUERY";
    pub const CHAT_QUERY: &str = "CHAT_QUERY";
    pub const DOC_GENERATE: &str = "DOC_GENERATE";
    pub const AUDIT_EXPORT: &str = "AUDIT_EXPORT";
    pub const ANONYMISED_EXPORT: &str = "ANONYMISED_EXPORT";
    pub const USER_MANAGE: &str = "USER_MANAGE";
    pub const MODEL_UPDATE: &str = "MODEL_UPDATE";
    pub const AUTH_DENIED: &str = "AUTH_DENIED";
}

const VALID_EVENT_TYPES: &[&str] = &[
    event_types::LOGIN,
    event_types::LOGIN_FAILED,
    event_types::LOGOUT,
    event_types::LOCK,
    event_types::UNLOCK,
    event_types::CASE_CREATE,
    event_types::CASE_ACCESS,
    event_types::FOLDER_ASSIGN,
    event_types::FILE_SCAN,
    event_types::FILE_PARSE,
    event_types::OCR_RUN,
    event_types::ANALYSIS_QUERY,
    event_types::CHAT_QUERY,
    event_types::DOC_GENERATE,
    event_types::AUDIT_EXPORT,
    event_types::ANONYMISED_EXPORT,
    event_types::USER_MANAGE,
    event_types::MODEL_UPDATE,
    event_types::AUTH_DENIED,
];

#[derive(Debug, Clone)]
pub struct AuditEventInput {
    pub event_type: String,
    pub user_id: Option<Uuid>,
    pub username: String,
    pub user_role: Option<UserRole>,
    pub case_id: Option<Uuid>,
    pub source_file_ref: Option<String>,
    pub model_version: Option<String>,
    pub details: serde_json::Value,
}

impl AuditEventInput {
    pub fn new(event_type: impl Into<String>, username: impl Into<String>) -> Self {
        Self {
            event_type: event_type.into(),
            user_id: None,
            username: username.into(),
            user_role: None,
            case_id: None,
            source_file_ref: None,
            model_version: None,
            details: serde_json::json!({}),
        }
    }

    pub fn with_user(mut self, user_id: Uuid, role: UserRole) -> Self {
        self.user_id = Some(user_id);
        self.user_role = Some(role);
        self
    }

    pub fn with_case_id(mut self, case_id: Uuid) -> Self {
        self.case_id = Some(case_id);
        self
    }

    pub fn with_source_file_ref(mut self, source_file_ref: impl Into<String>) -> Self {
        self.source_file_ref = Some(source_file_ref.into());
        self
    }

    pub fn with_model_version(mut self, model_version: impl Into<String>) -> Self {
        self.model_version = Some(model_version.into());
        self
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = details;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditQueryResponse {
    pub rows: Vec<AuditEventRecord>,
    pub total: i64,
    pub chain_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainVerificationReport {
    pub verified: bool,
    pub checked_count: usize,
    pub broken_at_id: Option<i64>,
    pub reason: Option<String>,
}

/// Returns the local workstation hostname via OS API (`hostname::get()`).
pub fn current_computer_name() -> String {
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "LOCAL-WORKSTATION".to_string())
}

/// Truncates a UTC timestamp to microsecond precision to match PostgreSQL `TIMESTAMPTZ`.
pub fn truncate_to_micros(dt: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(dt.timestamp_micros()).unwrap_or(dt)
}

/// Serializes any JSON value into canonical key-sorted compact JSON so hashes remain
/// 100% deterministic across PostgreSQL `JSONB` storage and retrieval.
pub fn canonical_json_string(value: &serde_json::Value) -> String {
    let normalized = canonicalize_json_value(value);
    serde_json::to_string(&normalized).unwrap_or_else(|_| "{}".to_string())
}

fn canonicalize_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: BTreeMap<&String, serde_json::Value> = map
                .iter()
                .map(|(k, v)| (k, canonicalize_json_value(v)))
                .collect();
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(canonicalize_json_value).collect())
        }
        other => other.clone(),
    }
}

/// Computes the canonical tamper-evident SHA-256 hash chain entry digest:
/// `sha256(prev_entry_hash | event_id | event_type | username | computer_name | case_id | source_file_ref | model_version | details_json | created_at)`
#[allow(clippy::too_many_arguments)]
pub fn compute_entry_hash(
    prev_entry_hash: &str,
    event_id: Uuid,
    event_type: &str,
    username: &str,
    computer_name: &str,
    case_id: Option<Uuid>,
    source_file_ref: Option<&str>,
    model_version: Option<&str>,
    details: &serde_json::Value,
    created_at: DateTime<Utc>,
) -> String {
    let ts = truncate_to_micros(created_at).to_rfc3339_opts(SecondsFormat::Micros, true);
    let case_part = case_id.map(|id| id.to_string()).unwrap_or_default();
    let file_part = source_file_ref.unwrap_or("");
    let model_part = model_version.unwrap_or("");
    let details_part = canonical_json_string(details);

    let preimage = format!(
        "{prev_entry_hash}|{event_id}|{event_type}|{username}|{computer_name}|{case_part}|{file_part}|{model_part}|{details_part}|{ts}"
    );
    compute_bytes_sha256(preimage.as_bytes())
}

pub struct AuditService;

impl AuditService {
    /// Appends a tamper-evident hash-chained event to `audit_logs` under a transaction-scoped
    /// advisory lock to prevent concurrent chain forks.
    pub async fn record_event(
        pool: &PgPool,
        input: AuditEventInput,
    ) -> AppResult<AuditEventRecord> {
        if !VALID_EVENT_TYPES.contains(&input.event_type.as_str()) {
            return Err(AppError::validation(
                "eventType",
                format!("Unsupported audit event type '{}'.", input.event_type),
            ));
        }

        let event_id = Uuid::new_v4();
        let computer_name = current_computer_name();
        let created_at = truncate_to_micros(Utc::now());
        let details_normalized = canonicalize_json_value(&input.details);

        let mut tx = pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(AUDIT_CHAIN_ADVISORY_LOCK_KEY)
            .execute(&mut *tx)
            .await?;

        let prev_entry_hash: String =
            sqlx::query_scalar("SELECT entry_hash FROM audit_logs ORDER BY id DESC LIMIT 1")
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or_else(|| GENESIS_ENTRY_HASH.to_string());

        let entry_hash = compute_entry_hash(
            &prev_entry_hash,
            event_id,
            &input.event_type,
            &input.username,
            &computer_name,
            input.case_id,
            input.source_file_ref.as_deref(),
            input.model_version.as_deref(),
            &details_normalized,
            created_at,
        );

        let id: i64 = sqlx::query_scalar(
            r#"
            INSERT INTO audit_logs (
                event_id, event_type, user_id, username, user_role, computer_name,
                case_id, source_file_ref, model_version, details_json,
                prev_entry_hash, entry_hash, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
            RETURNING id
            "#,
        )
        .bind(event_id)
        .bind(&input.event_type)
        .bind(input.user_id)
        .bind(&input.username)
        .bind(input.user_role.map(|r| r.as_db_str()))
        .bind(&computer_name)
        .bind(input.case_id)
        .bind(&input.source_file_ref)
        .bind(&input.model_version)
        .bind(&details_normalized)
        .bind(&prev_entry_hash)
        .bind(&entry_hash)
        .bind(created_at)
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(AuditEventRecord {
            id,
            event_id,
            event_type: input.event_type,
            user_id: input.user_id,
            username: input.username,
            user_role: input.user_role,
            computer_name,
            case_id: input.case_id,
            source_file_ref: input.source_file_ref,
            model_version: input.model_version,
            details: details_normalized,
            prev_entry_hash,
            entry_hash,
            created_at,
        })
    }

    /// Walks the entire `audit_logs` table in ascending `id` order and verifies
    /// both `prev_entry_hash` continuity and SHA-256 recomputation for every row.
    pub async fn verify_hash_chain_detailed(pool: &PgPool) -> AppResult<ChainVerificationReport> {
        let rows = sqlx::query(
            r#"
            SELECT id, event_id, event_type, username, computer_name, case_id,
                   source_file_ref, model_version, details_json,
                   prev_entry_hash, entry_hash, created_at
            FROM audit_logs
            ORDER BY id ASC
            "#,
        )
        .fetch_all(pool)
        .await?;

        let mut expected_prev = GENESIS_ENTRY_HASH.to_string();
        for (idx, row) in rows.iter().enumerate() {
            let id: i64 = row.try_get("id")?;
            let event_id: Uuid = row.try_get("event_id")?;
            let event_type: String = row.try_get("event_type")?;
            let username: String = row.try_get("username")?;
            let computer_name: String = row.try_get("computer_name")?;
            let case_id: Option<Uuid> = row.try_get("case_id")?;
            let source_file_ref: Option<String> = row.try_get("source_file_ref")?;
            let model_version: Option<String> = row.try_get("model_version")?;
            let details: serde_json::Value = row.try_get("details_json")?;
            let prev_entry_hash: String = row.try_get("prev_entry_hash")?;
            let entry_hash: String = row.try_get("entry_hash")?;
            let created_at: DateTime<Utc> = row.try_get("created_at")?;

            if prev_entry_hash != expected_prev {
                return Ok(ChainVerificationReport {
                    verified: false,
                    checked_count: idx + 1,
                    broken_at_id: Some(id),
                    reason: Some(format!(
                        "Previous hash mismatch at audit_logs.id={id}: expected {expected_prev}, found {prev_entry_hash}"
                    )),
                });
            }

            let recomputed = compute_entry_hash(
                &prev_entry_hash,
                event_id,
                &event_type,
                &username,
                &computer_name,
                case_id,
                source_file_ref.as_deref(),
                model_version.as_deref(),
                &details,
                created_at,
            );

            if recomputed != entry_hash {
                return Ok(ChainVerificationReport {
                    verified: false,
                    checked_count: idx + 1,
                    broken_at_id: Some(id),
                    reason: Some(format!(
                        "Entry hash mismatch at audit_logs.id={id}: expected {recomputed}, found {entry_hash}"
                    )),
                });
            }

            expected_prev = entry_hash;
        }

        Ok(ChainVerificationReport {
            verified: true,
            checked_count: rows.len(),
            broken_at_id: None,
            reason: None,
        })
    }

    /// Returns `true` if every row in `audit_logs` forms a valid, untampered hash chain.
    pub async fn verify_hash_chain(pool: &PgPool) -> AppResult<bool> {
        Ok(Self::verify_hash_chain_detailed(pool).await?.verified)
    }

    /// Queries audit logs with filters, pagination, total count, and full hash-chain status.
    /// Callers MUST enforce `UserRole::Admin` (or call `query_audit_logs_for_actor`).
    pub async fn query_audit_logs(
        pool: &PgPool,
        filter: &AuditQueryFilter,
    ) -> AppResult<AuditQueryResponse> {
        let mut count_qb: QueryBuilder<Postgres> =
            QueryBuilder::new("SELECT COUNT(*) FROM audit_logs WHERE 1=1");
        apply_audit_filter(&mut count_qb, filter);
        let total: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

        let limit = filter.limit.unwrap_or(100).clamp(1, 5_000);
        let offset = filter.offset.unwrap_or(0).max(0);

        let mut select_qb: QueryBuilder<Postgres> = QueryBuilder::new(
            r#"
            SELECT id, event_id, event_type, user_id, username, user_role, computer_name,
                   case_id, source_file_ref, model_version, details_json,
                   prev_entry_hash, entry_hash, created_at
            FROM audit_logs
            WHERE 1=1
            "#,
        );
        apply_audit_filter(&mut select_qb, filter);
        select_qb.push(" ORDER BY id DESC LIMIT ");
        select_qb.push_bind(limit);
        select_qb.push(" OFFSET ");
        select_qb.push_bind(offset);

        let db_rows = select_qb.build().fetch_all(pool).await?;
        let mut rows = Vec::with_capacity(db_rows.len());
        for row in db_rows {
            rows.push(map_audit_row(&row)?);
        }

        let chain_verified = Self::verify_hash_chain(pool).await?;

        Ok(AuditQueryResponse {
            rows,
            total,
            chain_verified,
        })
    }

    /// Admin-only audit query with built-in role verification and `AUTH_DENIED` logging.
    pub async fn query_audit_logs_for_actor(
        pool: &PgPool,
        filter: &AuditQueryFilter,
        actor: &UserAccount,
    ) -> AppResult<AuditQueryResponse> {
        if actor.role != UserRole::Admin {
            Self::record_event(
                pool,
                AuditEventInput::new(event_types::AUTH_DENIED, &actor.username)
                    .with_user(actor.id, actor.role)
                    .with_details(serde_json::json!({
                        "action": "admin:audit_view",
                        "requiredRole": "ADMIN",
                        "actualRole": actor.role.as_db_str()
                    })),
            )
            .await?;
            return Err(AppError::forbidden_role("admin:audit_view"));
        }
        Self::query_audit_logs(pool, filter).await
    }

    /// Admin-only audit export to JSON or CSV in `output_dir`, computing the export file's
    /// SHA-256 hash and recording an `AUDIT_EXPORT` event in the append-only audit trail.
    pub async fn export_audit_logs(
        pool: &PgPool,
        filter: &AuditQueryFilter,
        format: &str,
        output_dir: &Path,
        actor: &UserAccount,
    ) -> AppResult<AuditExportResult> {
        if actor.role != UserRole::Admin {
            Self::record_event(
                pool,
                AuditEventInput::new(event_types::AUTH_DENIED, &actor.username)
                    .with_user(actor.id, actor.role)
                    .with_details(serde_json::json!({
                        "action": "admin:audit_export",
                        "requiredRole": "ADMIN",
                        "actualRole": actor.role.as_db_str()
                    })),
            )
            .await?;
            return Err(AppError::forbidden_role("admin:audit_export"));
        }

        let norm_format = format.trim().to_ascii_uppercase();
        if norm_format != "JSON" && norm_format != "CSV" {
            return Err(AppError::validation(
                "format",
                "Audit export format must be 'JSON' or 'CSV'.",
            ));
        }

        fs::create_dir_all(output_dir)?;

        let mut select_qb: QueryBuilder<Postgres> = QueryBuilder::new(
            r#"
            SELECT id, event_id, event_type, user_id, username, user_role, computer_name,
                   case_id, source_file_ref, model_version, details_json,
                   prev_entry_hash, entry_hash, created_at
            FROM audit_logs
            WHERE 1=1
            "#,
        );
        apply_audit_filter(&mut select_qb, filter);
        select_qb.push(" ORDER BY id ASC");
        if let Some(limit) = filter.limit {
            select_qb.push(" LIMIT ");
            select_qb.push_bind(limit.clamp(1, 100_000));
        }
        if let Some(offset) = filter.offset {
            select_qb.push(" OFFSET ");
            select_qb.push_bind(offset.max(0));
        }

        let db_rows = select_qb.build().fetch_all(pool).await?;
        let mut records = Vec::with_capacity(db_rows.len());
        for row in db_rows {
            records.push(map_audit_row(&row)?);
        }

        let chain_verified = Self::verify_hash_chain(pool).await?;
        let exported_at = Utc::now();
        let ext = if norm_format == "JSON" { "json" } else { "csv" };
        let file_name = format!(
            "audit-export-{}-{}.{ext}",
            exported_at.format("%Y%m%dT%H%M%SZ"),
            &Uuid::new_v4().to_string()[..8]
        );
        let export_path = output_dir.join(file_name);

        if norm_format == "JSON" {
            let envelope = serde_json::json!({
                "formatVersion": "1.0.0",
                "exportedAt": exported_at,
                "exportedBy": actor.username,
                "chainVerified": chain_verified,
                "recordCount": records.len(),
                "records": records
            });
            let bytes = serde_json::to_vec_pretty(&envelope).map_err(|err| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed to serialize JSON audit export: {err}"),
                )
            })?;
            fs::write(&export_path, bytes)?;
        } else {
            let mut wtr = csv::Writer::from_path(&export_path).map_err(|err| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed to create CSV audit export: {err}"),
                )
            })?;
            wtr.write_record([
                "id",
                "event_id",
                "event_type",
                "user_id",
                "username",
                "user_role",
                "computer_name",
                "case_id",
                "source_file_ref",
                "model_version",
                "details_json",
                "prev_entry_hash",
                "entry_hash",
                "created_at",
            ])
            .map_err(|err| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed to write CSV header: {err}"),
                )
            })?;

            for rec in &records {
                wtr.write_record([
                    rec.id.to_string(),
                    rec.event_id.to_string(),
                    rec.event_type.clone(),
                    rec.user_id.map(|u| u.to_string()).unwrap_or_default(),
                    rec.username.clone(),
                    rec.user_role
                        .map(|r| r.as_db_str().to_string())
                        .unwrap_or_default(),
                    rec.computer_name.clone(),
                    rec.case_id.map(|u| u.to_string()).unwrap_or_default(),
                    rec.source_file_ref.clone().unwrap_or_default(),
                    rec.model_version.clone().unwrap_or_default(),
                    canonical_json_string(&rec.details),
                    rec.prev_entry_hash.clone(),
                    rec.entry_hash.clone(),
                    rec.created_at.to_rfc3339_opts(SecondsFormat::Micros, true),
                ])
                .map_err(|err| {
                    AppError::new(
                        ErrorCode::InternalError,
                        format!("Failed to write CSV audit row: {err}"),
                    )
                })?;
            }
            wtr.flush().map_err(|err| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed to flush CSV audit export: {err}"),
                )
            })?;
        }

        let (sha256_hash, _) = compute_file_sha256_readonly(&export_path)?;
        let clean_path = display_clean_path(&export_path);

        Self::record_event(
            pool,
            AuditEventInput::new(event_types::AUDIT_EXPORT, &actor.username)
                .with_user(actor.id, actor.role)
                .with_source_file_ref(&clean_path)
                .with_details(serde_json::json!({
                    "format": norm_format,
                    "recordCount": records.len(),
                    "sha256Hash": sha256_hash,
                    "chainVerified": chain_verified
                })),
        )
        .await?;

        Ok(AuditExportResult {
            export_path: clean_path,
            format: norm_format,
            record_count: records.len(),
            sha256_hash,
            chain_verified,
            exported_at,
        })
    }

    /// Admin-only FR-15.6 anonymised case data export replacing PII fields with
    /// deterministic pseudonymous tokens, hashing the output, and logging `ANONYMISED_EXPORT`.
    pub async fn export_anonymised_cases(
        pool: &PgPool,
        case_ids: Option<&[Uuid]>,
        output_dir: &Path,
        actor: &UserAccount,
    ) -> AppResult<AnonymisedExportResult> {
        anonymise::export_anonymised_cases_impl(pool, case_ids, output_dir, actor).await
    }
}

fn apply_audit_filter<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a AuditQueryFilter) {
    if let Some(ref event_type) = filter.event_type {
        let trimmed = event_type.trim();
        if !trimmed.is_empty() {
            qb.push(" AND event_type = ");
            qb.push_bind(trimmed.to_string());
        }
    }
    if let Some(ref username) = filter.username {
        let trimmed = username.trim();
        if !trimmed.is_empty() {
            qb.push(" AND username = ");
            qb.push_bind(trimmed.to_string());
        }
    }
    if let Some(case_id) = filter.case_id {
        qb.push(" AND case_id = ");
        qb.push_bind(case_id);
    }
    if let Some(from_iso) = filter.from_iso {
        qb.push(" AND created_at >= ");
        qb.push_bind(from_iso);
    }
    if let Some(to_iso) = filter.to_iso {
        qb.push(" AND created_at <= ");
        qb.push_bind(to_iso);
    }
}

fn map_audit_row(row: &sqlx::postgres::PgRow) -> AppResult<AuditEventRecord> {
    let role_opt: Option<String> = row.try_get("user_role")?;
    let user_role = match role_opt {
        Some(ref r) => UserRole::from_db_str(r),
        None => None,
    };

    Ok(AuditEventRecord {
        id: row.try_get("id")?,
        event_id: row.try_get("event_id")?,
        event_type: row.try_get("event_type")?,
        user_id: row.try_get("user_id")?,
        username: row.try_get("username")?,
        user_role,
        computer_name: row.try_get("computer_name")?,
        case_id: row.try_get("case_id")?,
        source_file_ref: row.try_get("source_file_ref")?,
        model_version: row.try_get("model_version")?,
        details: row.try_get("details_json")?,
        prev_entry_hash: row.try_get("prev_entry_hash")?,
        entry_hash: row.try_get("entry_hash")?,
        created_at: row.try_get("created_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_and_entry_hash_are_deterministic_regardless_of_key_order() {
        let a = serde_json::json!({"z": 1, "a": {"d": true, "b": "x"}});
        let b = serde_json::json!({"a": {"b": "x", "d": true}, "z": 1});
        assert_eq!(canonical_json_string(&a), canonical_json_string(&b));

        let eid = Uuid::new_v4();
        let now = Utc::now();
        let h1 = compute_entry_hash(
            GENESIS_ENTRY_HASH,
            eid,
            event_types::LOGIN,
            "admin",
            "HOST1",
            None,
            None,
            None,
            &a,
            now,
        );
        let h2 = compute_entry_hash(
            GENESIS_ENTRY_HASH,
            eid,
            event_types::LOGIN,
            "admin",
            "HOST1",
            None,
            None,
            None,
            &b,
            now,
        );
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
    }
}
