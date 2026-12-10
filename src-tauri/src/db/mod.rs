//! Localhost-only PostgreSQL pool, idempotent migrations, initial seeding,
//! health diagnostics, and logical metadata backup/verification.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::audit::{event_types, AuditEventInput, AuditService};
use crate::contracts::{ModelReleaseInfo, UserAccount, UserRole};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::integrity::{compute_bytes_sha256, compute_file_sha256_readonly, display_clean_path};

pub const DEFAULT_ADMIN_USERNAME: &str = "admin";
pub const DEFAULT_ADMIN_PASSWORD: &str = "Admin@123456";
pub const DEFAULT_IO_USERNAME: &str = "io_chennai";
pub const DEFAULT_IO_PASSWORD: &str = "Officer@123456";
pub const DEFAULT_MOCK_MODEL_NAME: &str = "mock-deterministic";
pub const DEFAULT_MOCK_MODEL_VERSION: &str = "v1.0.0";

const SEED_ADVISORY_LOCK_KEY: i64 = 7_741_002;

const REQUIRED_CORE_TABLES: &[&str] = &[
    "users",
    "sessions",
    "cases",
    "evidence_files",
    "parse_jobs",
    "parse_rejections",
    "cdr_records",
    "ipdr_records",
    "caf_records",
    "bank_transactions",
    "ocr_extracts",
    "case_indicators",
    "chat_messages",
    "chat_summaries",
    "document_templates",
    "generated_documents",
    "model_releases",
    "audit_logs",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDbTarget {
    pub hosts: Vec<String>,
    pub database_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbHealthStatus {
    pub healthy: bool,
    pub database_name: String,
    pub server_version: String,
    pub loopback_only: bool,
    pub schema_migrations_applied: i64,
    pub audit_trigger_active: bool,
    pub table_counts: BTreeMap<String, i64>,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationRecord {
    pub version: i64,
    pub description: String,
    pub installed_on: DateTime<Utc>,
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupUserMetadata {
    pub id: Uuid,
    pub username: String,
    pub full_name: String,
    pub badge_number: Option<String>,
    pub role: UserRole,
    pub is_active: bool,
    pub inactivity_timeout_mins: i32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupCaseMetadata {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub status: String,
    pub evidence_file_count: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditChainSummary {
    pub total_events: i64,
    pub latest_event_id: Option<Uuid>,
    pub latest_entry_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogicalBackupSnapshot {
    pub format_version: String,
    pub exported_at: DateTime<Utc>,
    pub database_name: String,
    pub server_version: String,
    pub applied_migrations: Vec<MigrationRecord>,
    pub table_counts: BTreeMap<String, i64>,
    pub users_metadata: Vec<BackupUserMetadata>,
    pub model_releases: Vec<ModelReleaseInfo>,
    pub cases_metadata: Vec<BackupCaseMetadata>,
    pub audit_chain_summary: AuditChainSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbBackupResult {
    pub backup_path: String,
    pub sha256_hash: String,
    pub database_name: String,
    pub schema_version: i64,
    pub exported_at: DateTime<Utc>,
    pub table_counts: BTreeMap<String, i64>,
}

/// Core local PostgreSQL wrapper strictly bound to loopback (`127.0.0.1`, `localhost`, or `::1`).
#[derive(Clone)]
pub struct CoreDb {
    pool: PgPool,
    target: ParsedDbTarget,
}

impl fmt::Debug for CoreDb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreDb")
            .field("hosts", &self.target.hosts)
            .field("database_name", &self.target.database_name)
            .finish()
    }
}

fn is_allowed_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    trimmed == "127.0.0.1" || trimmed.eq_ignore_ascii_case("localhost") || trimmed == "::1"
}

/// Validates that a PostgreSQL connection URL targets ONLY local loopback interfaces
/// (`127.0.0.1`, `localhost`, or `[::1]`) across both authority host entries and
/// libpq `host`/`hostaddr` query parameters.
pub fn validate_loopback_database_url(database_url: &str) -> AppResult<ParsedDbTarget> {
    let trimmed = database_url.trim();
    let after_scheme = trimmed
        .strip_prefix("postgres://")
        .or_else(|| trimmed.strip_prefix("postgresql://"))
        .ok_or_else(|| {
            AppError::validation(
                "databaseUrl",
                "DATABASE_URL must use postgres:// or postgresql:// scheme.",
            )
        })?;

    let (before_query, query_opt) = match after_scheme.split_once('?') {
        Some((left, right)) => (left, Some(right)),
        None => (after_scheme, None),
    };

    let (authority, path_part) = match before_query.split_once('/') {
        Some((auth, path)) => (auth, path),
        None => (before_query, ""),
    };

    // Strip optional userinfo (use rsplit_once to safely handle '@' inside passwords).
    let host_list_str = match authority.rsplit_once('@') {
        Some((_userinfo, host_part)) => host_part,
        None => authority,
    };

    let mut parsed_hosts = Vec::new();
    for raw_entry in host_list_str.split(',') {
        let entry = raw_entry.trim();
        if entry.is_empty() {
            continue;
        }

        let host_only = if let Some(rest) = entry.strip_prefix('[') {
            let (ipv6, after_bracket) = rest.split_once(']').ok_or_else(|| {
                AppError::validation("databaseUrl", "Malformed IPv6 host in DATABASE_URL.")
            })?;
            if !after_bracket.is_empty() {
                let port_str = after_bracket.strip_prefix(':').ok_or_else(|| {
                    AppError::validation("databaseUrl", "Malformed IPv6 port in DATABASE_URL.")
                })?;
                if port_str.parse::<u16>().is_err() {
                    return Err(AppError::validation(
                        "databaseUrl",
                        "Invalid port number in DATABASE_URL.",
                    ));
                }
            }
            ipv6
        } else if let Some((h, port_str)) = entry.rsplit_once(':') {
            if port_str.parse::<u16>().is_err() {
                return Err(AppError::validation(
                    "databaseUrl",
                    "Invalid port number in DATABASE_URL.",
                ));
            }
            h
        } else {
            entry
        };

        if !is_allowed_loopback_host(host_only) {
            return Err(AppError::validation(
                "databaseUrl",
                format!(
                    "Non-loopback PostgreSQL host '{host_only}' is forbidden; only 127.0.0.1, localhost, or ::1 are allowed."
                ),
            ));
        }
        parsed_hosts.push(host_only.to_ascii_lowercase());
    }

    if let Some(query) = query_opt {
        for pair in query.split('&') {
            if let Some((key, val)) = pair.split_once('=') {
                if key.eq_ignore_ascii_case("host") || key.eq_ignore_ascii_case("hostaddr") {
                    for q_host in val.split(',') {
                        let cleaned = q_host.trim().trim_matches(|c| c == '[' || c == ']');
                        if cleaned.is_empty() || !is_allowed_loopback_host(cleaned) {
                            return Err(AppError::validation(
                                "databaseUrl",
                                format!(
                                    "Non-loopback PostgreSQL query parameter '{key}={cleaned}' is forbidden."
                                ),
                            ));
                        }
                        parsed_hosts.push(cleaned.to_ascii_lowercase());
                    }
                }
            }
        }
    }

    if parsed_hosts.is_empty() {
        return Err(AppError::validation(
            "databaseUrl",
            "DATABASE_URL must explicitly specify a loopback host (127.0.0.1 or localhost).",
        ));
    }

    let database_name = path_part.split('/').next().unwrap_or("").trim().to_string();

    Ok(ParsedDbTarget {
        hosts: parsed_hosts,
        database_name: if database_name.is_empty() {
            "postgres".to_string()
        } else {
            database_name
        },
    })
}

impl CoreDb {
    /// Validates loopback target, creates a PostgreSQL connection pool, executes
    /// embedded `sqlx` migrations idempotently, and seeds default local accounts
    /// and the default offline mock model release if tables are empty.
    pub async fn connect_and_migrate(database_url: &str) -> AppResult<Self> {
        let target = validate_loopback_database_url(database_url)?;

        let pool = PgPoolOptions::new()
            .max_connections(10)
            .acquire_timeout(Duration::from_secs(10))
            .connect(database_url)
            .await
            .map_err(|err| {
                tracing::error!("Failed to connect to local PostgreSQL: {err}");
                AppError::new(
                    ErrorCode::DatabaseError,
                    "Failed to connect to local loopback PostgreSQL instance.",
                )
            })?;

        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .map_err(|err| {
                tracing::error!("Database migration failed: {err}");
                AppError::new(
                    ErrorCode::DatabaseError,
                    format!("Database migration failed: {err}"),
                )
            })?;

        seed_defaults(&pool).await?;

        let db = Self { pool, target };
        db.startup_check().await?;
        Ok(db)
    }

    /// Returns a reference to the underlying `PgPool`.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Returns the parsed local database name.
    pub fn database_name(&self) -> &str {
        &self.target.database_name
    }

    /// Re-runs idempotent migrations and returns the total applied migration count.
    pub async fn reapply_migrations(&self) -> AppResult<i64> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(|err| {
                AppError::new(
                    ErrorCode::DatabaseError,
                    format!("Database migration re-application failed: {err}"),
                )
            })?;

        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = TRUE")
                .fetch_one(&self.pool)
                .await?;
        Ok(count)
    }

    /// Performs startup verification: confirms connectivity, required schema tables,
    /// applied migrations, and the FR-13.2 append-only trigger on `audit_logs`.
    pub async fn startup_check(&self) -> AppResult<DbHealthStatus> {
        let status = self.health_check().await?;
        if !status.healthy {
            return Err(AppError::new(
                ErrorCode::DatabaseError,
                "Local database startup check failed: required schema or audit trigger is missing.",
            ));
        }
        Ok(status)
    }

    /// Runs live health diagnostics against the local PostgreSQL database.
    pub async fn health_check(&self) -> AppResult<DbHealthStatus> {
        let ping: i32 = sqlx::query_scalar("SELECT 1").fetch_one(&self.pool).await?;
        let db_name: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&self.pool)
            .await?;
        let server_version: String = sqlx::query_scalar("SELECT version()")
            .fetch_one(&self.pool)
            .await?;

        let existing_tables: Vec<String> = sqlx::query_scalar(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'",
        )
        .fetch_all(&self.pool)
        .await?;

        let all_tables_present = REQUIRED_CORE_TABLES
            .iter()
            .all(|req| existing_tables.iter().any(|t| t == req));

        let audit_trigger_active: bool = sqlx::query_scalar(
            r#"
            SELECT EXISTS (
                SELECT 1
                FROM pg_trigger t
                JOIN pg_class c ON c.oid = t.tgrelid
                WHERE c.relname = 'audit_logs'
                  AND t.tgname = 'trg_audit_logs_no_update_delete'
                  AND t.tgenabled <> 'D'
            )
            "#,
        )
        .fetch_one(&self.pool)
        .await?;

        let migrations_applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = TRUE")
                .fetch_one(&self.pool)
                .await
                .unwrap_or(0);

        let table_counts = collect_core_table_counts(&self.pool).await?;

        let healthy =
            ping == 1 && all_tables_present && audit_trigger_active && migrations_applied >= 1;

        Ok(DbHealthStatus {
            healthy,
            database_name: db_name,
            server_version,
            loopback_only: true,
            schema_migrations_applied: migrations_applied,
            audit_trigger_active,
            table_counts,
            checked_at: Utc::now(),
        })
    }

    /// Exports a logical JSON backup snapshot of database metadata and schema state
    /// to `backup_dir` without exposing password hashes or raw case PII in files or logs.
    pub async fn export_logical_backup(&self, backup_dir: &Path) -> AppResult<DbBackupResult> {
        fs::create_dir_all(backup_dir)?;

        let exported_at = Utc::now();
        let db_name: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&self.pool)
            .await?;
        let server_version: String = sqlx::query_scalar("SELECT version()")
            .fetch_one(&self.pool)
            .await?;

        let migration_rows = sqlx::query(
            r#"
            SELECT version, description, installed_on, success
            FROM _sqlx_migrations
            ORDER BY version ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut applied_migrations = Vec::with_capacity(migration_rows.len());
        let mut latest_schema_version: i64 = 0;
        for row in migration_rows {
            let version: i64 = row.try_get("version")?;
            if version > latest_schema_version {
                latest_schema_version = version;
            }
            applied_migrations.push(MigrationRecord {
                version,
                description: row.try_get("description")?,
                installed_on: row.try_get("installed_on")?,
                success: row.try_get("success")?,
            });
        }

        let table_counts = collect_core_table_counts(&self.pool).await?;

        let user_rows = sqlx::query(
            r#"
            SELECT id, username, full_name, badge_number, role, is_active,
                   inactivity_timeout_mins, created_at
            FROM users
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut users_metadata = Vec::with_capacity(user_rows.len());
        for row in user_rows {
            let role_str: String = row.try_get("role")?;
            let role = UserRole::from_db_str(&role_str).ok_or_else(|| {
                AppError::new(
                    ErrorCode::DatabaseError,
                    format!("Unknown user role in database: {role_str}"),
                )
            })?;
            users_metadata.push(BackupUserMetadata {
                id: row.try_get("id")?,
                username: row.try_get("username")?,
                full_name: row.try_get("full_name")?,
                badge_number: row.try_get("badge_number")?,
                role,
                is_active: row.try_get("is_active")?,
                inactivity_timeout_mins: row.try_get("inactivity_timeout_mins")?,
                created_at: row.try_get("created_at")?,
            });
        }

        let model_releases = list_model_releases(&self.pool).await?;

        let case_rows = sqlx::query(
            r#"
            SELECT c.id, c.owner_user_id, c.status, c.created_at,
                   COUNT(e.id) AS evidence_file_count
            FROM cases c
            LEFT JOIN evidence_files e ON e.case_id = c.id
            GROUP BY c.id
            ORDER BY c.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut cases_metadata = Vec::with_capacity(case_rows.len());
        for row in case_rows {
            cases_metadata.push(BackupCaseMetadata {
                id: row.try_get("id")?,
                owner_user_id: row.try_get("owner_user_id")?,
                status: row.try_get("status")?,
                evidence_file_count: row.try_get("evidence_file_count")?,
                created_at: row.try_get("created_at")?,
            });
        }

        let total_events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_logs")
            .fetch_one(&self.pool)
            .await?;
        let latest_audit =
            sqlx::query("SELECT event_id, entry_hash FROM audit_logs ORDER BY id DESC LIMIT 1")
                .fetch_optional(&self.pool)
                .await?;

        let (latest_event_id, latest_entry_hash) = match latest_audit {
            Some(row) => (
                Some(row.try_get("event_id")?),
                Some(row.try_get("entry_hash")?),
            ),
            None => (None, None),
        };

        let snapshot = LogicalBackupSnapshot {
            format_version: "1.0.0".to_string(),
            exported_at,
            database_name: db_name.clone(),
            server_version,
            applied_migrations,
            table_counts: table_counts.clone(),
            users_metadata,
            model_releases,
            cases_metadata,
            audit_chain_summary: AuditChainSummary {
                total_events,
                latest_event_id,
                latest_entry_hash,
            },
        };

        let file_name = format!(
            "db-logical-backup-{}-{}.json",
            exported_at.format("%Y%m%dT%H%M%SZ"),
            &Uuid::new_v4().to_string()[..8]
        );
        let backup_path = backup_dir.join(file_name);
        let json_bytes = serde_json::to_vec_pretty(&snapshot).map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to serialize logical DB backup: {err}"),
            )
        })?;
        fs::write(&backup_path, json_bytes)?;

        let (sha256_hash, _) = compute_file_sha256_readonly(&backup_path)?;
        let clean_path = display_clean_path(&backup_path);

        tracing::info!(
            database = %db_name,
            schema_version = latest_schema_version,
            sha256 = %sha256_hash,
            "Logical database metadata backup exported"
        );

        Ok(DbBackupResult {
            backup_path: clean_path,
            sha256_hash,
            database_name: db_name,
            schema_version: latest_schema_version,
            exported_at,
            table_counts,
        })
    }

    /// Verifies a previously exported logical backup file's SHA-256 integrity and
    /// deserializes its metadata snapshot for recovery validation.
    pub fn verify_logical_backup(
        backup_path: &Path,
        expected_sha256: &str,
    ) -> AppResult<LogicalBackupSnapshot> {
        let (actual_hash, _) = compute_file_sha256_readonly(backup_path)?;
        if !actual_hash.eq_ignore_ascii_case(expected_sha256.trim()) {
            return Err(AppError::new(
                ErrorCode::EvidenceHashMismatch,
                format!(
                    "Logical backup SHA-256 mismatch: expected {}, got {}",
                    expected_sha256, actual_hash
                ),
            ));
        }

        let raw = fs::read_to_string(backup_path)?;
        let snapshot: LogicalBackupSnapshot = serde_json::from_str(&raw).map_err(|err| {
            AppError::new(
                ErrorCode::ParseError,
                format!("Invalid logical backup JSON snapshot: {err}"),
            )
        })?;

        if snapshot.applied_migrations.is_empty() {
            return Err(AppError::new(
                ErrorCode::ValidationError,
                "Logical backup snapshot contains no applied migrations.",
            ));
        }

        Ok(snapshot)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterModelReleaseInput {
    pub model_name: String,
    pub version: String,
    pub provider: String,
    pub license: String,
    pub sha256_hash: String,
    pub endpoint_url: Option<String>,
    pub num_ctx: Option<i32>,
    pub supports_tools: Option<bool>,
    pub supports_think_disable: Option<bool>,
    pub activate: bool,
}

/// Admin-only: registers a local offline AI model release (`MOCK` or `OLLAMA`),
/// optionally activating it atomically, and logs `MODEL_UPDATE` to `audit_logs`.
pub async fn register_model_release(
    pool: &PgPool,
    input: RegisterModelReleaseInput,
    actor: &UserAccount,
) -> AppResult<ModelReleaseInfo> {
    if actor.role != UserRole::Admin {
        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::AUTH_DENIED, &actor.username)
                .with_user(actor.id, actor.role)
                .with_details(serde_json::json!({
                    "action": "admin:model_update",
                    "requiredRole": "ADMIN",
                    "actualRole": actor.role.as_db_str()
                })),
        )
        .await?;
        return Err(AppError::forbidden_role("admin:model_update"));
    }

    let model_name = input.model_name.trim();
    let version = input.version.trim();
    let provider = input.provider.trim().to_ascii_uppercase();
    let license = input.license.trim();
    let sha256 = input.sha256_hash.trim().to_ascii_lowercase();

    if model_name.is_empty() {
        return Err(AppError::validation("modelName", "Model name is required."));
    }
    if version.is_empty() {
        return Err(AppError::validation(
            "version",
            "Model version is required.",
        ));
    }
    if provider != "MOCK" && provider != "OLLAMA" && provider != "GEMINI" {
        return Err(AppError::validation(
            "provider",
            "Provider must be 'MOCK', 'OLLAMA', or 'GEMINI'.",
        ));
    }
    if license.is_empty() {
        return Err(AppError::validation(
            "license",
            "Model license is required.",
        ));
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::validation(
            "sha256Hash",
            "Model SHA-256 digest must be exactly 64 hex characters.",
        ));
    }

    let endpoint_url = input.endpoint_url.unwrap_or_else(|| match provider.as_str() {
        "OLLAMA" => "http://127.0.0.1:11434".to_string(),
        "GEMINI" => "https://generativelanguage.googleapis.com/v1beta".to_string(),
        _ => "local://mock-deterministic".to_string(),
    });
    let num_ctx = input.num_ctx.unwrap_or(8192).clamp(1024, 131_072);
    let supports_tools = input.supports_tools.unwrap_or(true);
    let supports_think_disable = input.supports_think_disable.unwrap_or(true);

    let config_json = serde_json::json!({
        "endpointUrl": endpoint_url,
        "numCtx": num_ctx,
        "supportsTools": supports_tools,
        "supportsThinkDisable": supports_think_disable
    });

    let mut tx = pool.begin().await?;
    if input.activate {
        sqlx::query("UPDATE model_releases SET is_active = FALSE WHERE is_active = TRUE")
            .execute(&mut *tx)
            .await?;
    }

    let row = sqlx::query(
        r#"
        INSERT INTO model_releases (
            model_name, version, provider, license, sha256_hash,
            is_active, config_json, installed_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, model_name, version, provider, license, sha256_hash,
                  is_active, config_json, installed_at
        "#,
    )
    .bind(model_name)
    .bind(version)
    .bind(&provider)
    .bind(license)
    .bind(&sha256)
    .bind(input.activate)
    .bind(&config_json)
    .bind(actor.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if let sqlx::Error::Database(ref db_err) = err {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::new(
                    ErrorCode::Conflict,
                    format!("Model release '{model_name}:{version}' already exists."),
                );
            }
        }
        AppError::from(err)
    })?;

    tx.commit().await?;

    let info = ModelReleaseInfo {
        id: row.try_get("id")?,
        model_name: row.try_get("model_name")?,
        version: row.try_get("version")?,
        provider: row.try_get("provider")?,
        license: row.try_get("license")?,
        sha256_hash: row.try_get("sha256_hash")?,
        is_active: row.try_get("is_active")?,
        endpoint_url,
        num_ctx,
        supports_tools,
        supports_think_disable,
        installed_at: row.try_get("installed_at")?,
    };

    AuditService::record_event(
        pool,
        AuditEventInput::new(event_types::MODEL_UPDATE, &actor.username)
            .with_user(actor.id, actor.role)
            .with_model_version(format!("{model_name}:{version}"))
            .with_details(serde_json::json!({
                "modelId": info.id,
                "provider": info.provider,
                "sha256Hash": info.sha256_hash,
                "activated": info.is_active
            })),
    )
    .await?;

    Ok(info)
}

/// Lists all registered local AI model releases ordered with active release first.
pub async fn list_model_releases(pool: &PgPool) -> AppResult<Vec<ModelReleaseInfo>> {
    let rows = sqlx::query(
        r#"
        SELECT id, model_name, version, provider, license, sha256_hash,
               is_active, config_json, installed_at
        FROM model_releases
        ORDER BY is_active DESC, installed_at DESC
        "#,
    )
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let config: serde_json::Value = row.try_get("config_json")?;
        let endpoint_url = config
            .get("endpointUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("local://mock-deterministic")
            .to_string();
        let num_ctx = config
            .get("numCtx")
            .and_then(|v| v.as_i64())
            .unwrap_or(8192) as i32;
        let supports_tools = config
            .get("supportsTools")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let supports_think_disable = config
            .get("supportsThinkDisable")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        out.push(ModelReleaseInfo {
            id: row.try_get("id")?,
            model_name: row.try_get("model_name")?,
            version: row.try_get("version")?,
            provider: row.try_get("provider")?,
            license: row.try_get("license")?,
            sha256_hash: row.try_get("sha256_hash")?,
            is_active: row.try_get("is_active")?,
            endpoint_url,
            num_ctx,
            supports_tools,
            supports_think_disable,
            installed_at: row.try_get("installed_at")?,
        });
    }
    Ok(out)
}

async fn collect_core_table_counts(pool: &PgPool) -> AppResult<BTreeMap<String, i64>> {
    let mut counts = BTreeMap::new();
    let tracked = [
        ("users", "SELECT COUNT(*) FROM users"),
        ("sessions", "SELECT COUNT(*) FROM sessions"),
        ("cases", "SELECT COUNT(*) FROM cases"),
        ("evidence_files", "SELECT COUNT(*) FROM evidence_files"),
        ("model_releases", "SELECT COUNT(*) FROM model_releases"),
        ("audit_logs", "SELECT COUNT(*) FROM audit_logs"),
    ];

    for (name, query) in tracked {
        let count: i64 = sqlx::query_scalar(query).fetch_one(pool).await?;
        counts.insert(name.to_string(), count);
    }
    Ok(counts)
}

/// Seeds default local accounts (`admin` and `io_chennai`) ONLY when `users` is empty,
/// and seeds the default active `mock-deterministic` (`v1.0.0`) model release ONLY
/// when `model_releases` is empty.
async fn seed_defaults(pool: &PgPool) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SEED_ADVISORY_LOCK_KEY)
        .execute(&mut *tx)
        .await?;

    let user_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;

    let mut seeded_admin_id: Option<Uuid> = None;

    if user_count == 0 {
        let (admin_hash, io_hash) = tokio::task::spawn_blocking(|| {
            let admin = bcrypt::hash(DEFAULT_ADMIN_PASSWORD, bcrypt::DEFAULT_COST);
            let io = bcrypt::hash(DEFAULT_IO_PASSWORD, bcrypt::DEFAULT_COST);
            (admin, io)
        })
        .await
        .map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Password hashing worker failed during seed: {err}"),
            )
        })?;

        let admin_hash = admin_hash.map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to hash default admin password: {err}"),
            )
        })?;
        let io_hash = io_hash.map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to hash default IO password: {err}"),
            )
        })?;

        let admin_id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO users (username, full_name, badge_number, role, password_hash, is_active, inactivity_timeout_mins)
            VALUES ($1, $2, $3, 'ADMIN', $4, TRUE, 30)
            RETURNING id
            "#,
        )
        .bind(DEFAULT_ADMIN_USERNAME)
        .bind("System Administrator")
        .bind("TNCCW-ADMIN-001")
        .bind(admin_hash)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO users (username, full_name, badge_number, role, password_hash, is_active, inactivity_timeout_mins)
            VALUES ($1, $2, $3, 'IO', $4, TRUE, 30)
            "#,
        )
        .bind(DEFAULT_IO_USERNAME)
        .bind("Inspector Chennai Cyber Crime")
        .bind("TNCCW-IO-001")
        .bind(io_hash)
        .execute(&mut *tx)
        .await?;

        seeded_admin_id = Some(admin_id);
    }

    let model_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM model_releases")
        .fetch_one(&mut *tx)
        .await?;

    if model_count == 0 {
        if seeded_admin_id.is_none() {
            seeded_admin_id = sqlx::query_scalar(
                "SELECT id FROM users WHERE role = 'ADMIN' ORDER BY created_at ASC LIMIT 1",
            )
            .fetch_optional(&mut *tx)
            .await?;
        }

        let model_hash = compute_bytes_sha256(
            format!("{DEFAULT_MOCK_MODEL_NAME}:{DEFAULT_MOCK_MODEL_VERSION}").as_bytes(),
        );
        let config_json = serde_json::json!({
            "endpointUrl": "local://mock-deterministic",
            "numCtx": 8192,
            "supportsTools": true,
            "supportsThinkDisable": true
        });

        sqlx::query(
            r#"
            INSERT INTO model_releases (
                model_name, version, provider, license, sha256_hash,
                is_active, config_json, installed_by
            )
            VALUES ($1, $2, 'MOCK', $3, $4, TRUE, $5, $6)
            ON CONFLICT (model_name, version) DO NOTHING
            "#,
        )
        .bind(DEFAULT_MOCK_MODEL_NAME)
        .bind(DEFAULT_MOCK_MODEL_VERSION)
        .bind("Internal Offline Deterministic Engine")
        .bind(model_hash)
        .bind(config_json)
        .bind(seeded_admin_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_loopback_urls() {
        let a = validate_loopback_database_url(
            "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/app_wt_core",
        )
        .unwrap();
        assert_eq!(a.hosts, vec!["127.0.0.1"]);
        assert_eq!(a.database_name, "app_wt_core");

        let b =
            validate_loopback_database_url("postgresql://user:p@ss@localhost:5432/mydb").unwrap();
        assert_eq!(b.hosts, vec!["localhost"]);
        assert_eq!(b.database_name, "mydb");

        let c = validate_loopback_database_url("postgres://postgres:pw@[::1]:5432/app_wt_core")
            .unwrap();
        assert_eq!(c.hosts, vec!["::1"]);
    }

    #[test]
    fn rejects_non_loopback_urls() {
        let bad_urls = [
            "postgres://postgres:pw@192.168.1.10:5432/app_wt_core",
            "postgres://postgres:pw@db.example.com:5432/app_wt_core",
            "postgres://postgres:pw@0.0.0.0:5432/app_wt_core",
            "postgres://postgres:pw@127.0.0.1.evil.com:5432/app_wt_core",
            "postgres://postgres:pw@127.0.0.1:5432,10.0.0.5:5432/app_wt_core",
            "postgres://postgres:pw@127.0.0.1:5432/app_wt_core?host=10.0.0.9",
            "http://127.0.0.1:5432/app_wt_core",
            "postgres:///app_wt_core",
        ];

        for url in bad_urls {
            let err = validate_loopback_database_url(url).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::ValidationError,
                "URL should fail: {url}"
            );
        }
    }
}
