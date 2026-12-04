//! Authentication, session lifecycle, inactivity lock, bcrypt verification,
//! backend RBAC enforcement, and Admin user management (FR-1.1 .. FR-1.4).

pub mod clock;
pub mod rbac;

pub use clock::{Clock, MockClock, SystemClock};
pub use rbac::{is_action_permitted, required_role_for_action};

use chrono::{DateTime, Duration, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::audit::{event_types, truncate_to_micros, AuditEventInput, AuditService};
use crate::contracts::{SessionInfo, UserAccount, UserRole};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::integrity::compute_bytes_sha256;

pub const DEFAULT_SESSION_TTL_HOURS: i64 = 12;
pub const DEFAULT_INACTIVITY_TIMEOUT_MINS: i32 = 30;
pub const MIN_INACTIVITY_TIMEOUT_MINS: i32 = 1;
pub const MAX_INACTIVITY_TIMEOUT_MINS: i32 = 480;
pub const USERNAME_MIN_LEN: usize = 3;
pub const USERNAME_MAX_LEN: usize = 64;
pub const PASSWORD_MIN_LEN: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchActivityResult {
    pub is_locked: bool,
    pub last_activity_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserInput {
    pub username: String,
    pub full_name: String,
    pub badge_number: Option<String>,
    pub role: UserRole,
    pub password: String,
    pub inactivity_timeout_mins: Option<i32>,
}

struct SessionRowData {
    session_id: Uuid,
    is_locked: bool,
    last_activity_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    password_hash: String,
    user: UserAccount,
}

/// Generates a cryptographically random 32-byte session token (64 lowercase hex chars).
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Computes the SHA-256 hash stored in `sessions.token_hash` (raw tokens are never persisted).
pub fn hash_session_token(token: &str) -> String {
    compute_bytes_sha256(token.as_bytes())
}

/// Hashes a plaintext password using `bcrypt::DEFAULT_COST` off the async executor.
pub async fn hash_password(password: &str) -> AppResult<String> {
    if password.len() < PASSWORD_MIN_LEN {
        return Err(AppError::validation(
            "password",
            format!("Password must be at least {PASSWORD_MIN_LEN} characters long."),
        ));
    }
    let pw = password.to_string();
    tokio::task::spawn_blocking(move || bcrypt::hash(pw, bcrypt::DEFAULT_COST))
        .await
        .map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Password hashing worker failed: {err}"),
            )
        })?
        .map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to hash password: {err}"),
            )
        })
}

/// Verifies a plaintext password against a stored bcrypt hash off the async executor.
pub async fn verify_password(password: &str, hash: &str) -> AppResult<bool> {
    let pw = password.to_string();
    let h = hash.to_string();
    tokio::task::spawn_blocking(move || bcrypt::verify(pw, &h))
        .await
        .map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Password verification worker failed: {err}"),
            )
        })?
        .map_err(|_| {
            AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Invalid username or password.",
            )
        })
}

pub struct AuthService;

impl AuthService {
    /// Authenticates a user via bcrypt, creates a SHA-256 hashed session token,
    /// updates `last_login_at`, and records `LOGIN` or `LOGIN_FAILED` in `audit_logs`.
    pub async fn login(
        pool: &PgPool,
        username: &str,
        password: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let trimmed_username = username.trim();
        if trimmed_username.is_empty() || password.is_empty() {
            AuditService::record_event(
                pool,
                AuditEventInput::new(
                    event_types::LOGIN_FAILED,
                    if trimmed_username.is_empty() {
                        "<empty>"
                    } else {
                        trimmed_username
                    },
                )
                .with_details(serde_json::json!({ "reason": "missing_credentials" })),
            )
            .await?;
            return Err(AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Invalid username or password.",
            ));
        }

        let user_row = sqlx::query(
            r#"
            SELECT id, username, full_name, badge_number, role, password_hash,
                   is_active, inactivity_timeout_mins, created_at, last_login_at
            FROM users
            WHERE username = $1
            "#,
        )
        .bind(trimmed_username)
        .fetch_optional(pool)
        .await?;

        let Some(row) = user_row else {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::LOGIN_FAILED, trimmed_username)
                    .with_details(serde_json::json!({ "reason": "user_not_found" })),
            )
            .await?;
            return Err(AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Invalid username or password.",
            ));
        };

        let (mut user, password_hash) = map_user_with_hash(&row)?;

        if !user.is_active {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::LOGIN_FAILED, &user.username)
                    .with_user(user.id, user.role)
                    .with_details(serde_json::json!({ "reason": "account_disabled" })),
            )
            .await?;
            return Err(AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Account is disabled. Contact the local Administrator.",
            ));
        }

        let verified = verify_password(password, &password_hash)
            .await
            .unwrap_or(false);
        if !verified {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::LOGIN_FAILED, &user.username)
                    .with_user(user.id, user.role)
                    .with_details(serde_json::json!({ "reason": "invalid_password" })),
            )
            .await?;
            return Err(AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Invalid username or password.",
            ));
        }

        let now = truncate_to_micros(clock.now());
        let expires_at = truncate_to_micros(now + Duration::hours(DEFAULT_SESSION_TTL_HOURS));
        let session_token = generate_session_token();
        let token_hash = hash_session_token(&session_token);

        let mut tx = pool.begin().await?;
        sqlx::query(
            r#"
            INSERT INTO sessions (user_id, token_hash, role, is_locked, last_activity_at, expires_at, created_at)
            VALUES ($1, $2, $3, FALSE, $4, $5, $4)
            "#,
        )
        .bind(user.id)
        .bind(&token_hash)
        .bind(user.role.as_db_str())
        .bind(now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;

        sqlx::query("UPDATE users SET last_login_at = $1, updated_at = $1 WHERE id = $2")
            .bind(now)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        user.last_login_at = Some(now);

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::LOGIN, &user.username)
                .with_user(user.id, user.role)
                .with_details(serde_json::json!({
                    "role": user.role.as_db_str(),
                    "inactivityTimeoutMins": user.inactivity_timeout_mins
                })),
        )
        .await?;

        Ok(SessionInfo {
            session_token,
            inactivity_timeout_mins: user.inactivity_timeout_mins,
            user,
            is_locked: false,
            last_activity_at: now,
            expires_at,
        })
    }

    /// Deletes the session identified by `token` and logs `LOGOUT`.
    pub async fn logout(pool: &PgPool, token: &str) -> AppResult<()> {
        let Some(data) = fetch_session_by_token(pool, token).await? else {
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Session is invalid or already logged out.",
            ));
        };

        sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(data.session_id)
            .execute(pool)
            .await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::LOGOUT, &data.user.username)
                .with_user(data.user.id, data.user.role)
                .with_details(serde_json::json!({ "sessionId": data.session_id })),
        )
        .await?;

        Ok(())
    }

    /// Validates an active, unlocked session. Enforces expiration AND inactivity timeout
    /// (`now - last_activity_at >= inactivity_timeout_mins`). If inactivity timeout is exceeded,
    /// marks the session locked in PostgreSQL, logs `LOCK`, and returns `AuthSessionLocked`.
    pub async fn validate_session(
        pool: &PgPool,
        token: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let state = Self::get_session_state(pool, token, clock).await?;
        if state.is_locked {
            return Err(AppError::new(
                ErrorCode::AuthSessionLocked,
                "Session is locked due to inactivity or manual lock. Re-enter password to unlock.",
            ));
        }
        Ok(state)
    }

    /// Loads current session state after enforcing expiration and inactivity auto-lock.
    /// Unlike `validate_session`, returns `Ok(SessionInfo { is_locked: true, .. })` when
    /// locked so UI lock screens can display the locked user context.
    pub async fn get_session_state(
        pool: &PgPool,
        token: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let Some(data) = fetch_session_by_token(pool, token).await? else {
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Authentication required.",
            ));
        };

        if !data.user.is_active {
            sqlx::query("DELETE FROM sessions WHERE id = $1")
                .bind(data.session_id)
                .execute(pool)
                .await?;
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Account has been deactivated.",
            ));
        }

        let now = truncate_to_micros(clock.now());
        if now >= data.expires_at {
            sqlx::query("DELETE FROM sessions WHERE id = $1")
                .bind(data.session_id)
                .execute(pool)
                .await?;
            return Err(AppError::new(
                ErrorCode::AuthSessionExpired,
                "Session has expired. Please log in again.",
            ));
        }

        let mut is_locked = data.is_locked;
        if !is_locked {
            let timeout = Duration::minutes(i64::from(data.user.inactivity_timeout_mins));
            let elapsed = now.signed_duration_since(data.last_activity_at);
            if elapsed >= timeout {
                sqlx::query("UPDATE sessions SET is_locked = TRUE WHERE id = $1")
                    .bind(data.session_id)
                    .execute(pool)
                    .await?;
                is_locked = true;

                AuditService::record_event(
                    pool,
                    AuditEventInput::new(event_types::LOCK, &data.user.username)
                        .with_user(data.user.id, data.user.role)
                        .with_details(serde_json::json!({
                            "reason": "inactivity_timeout",
                            "inactivityTimeoutMins": data.user.inactivity_timeout_mins
                        })),
                )
                .await?;
            }
        }

        Ok(SessionInfo {
            session_token: token.to_string(),
            inactivity_timeout_mins: data.user.inactivity_timeout_mins,
            user: data.user,
            is_locked,
            last_activity_at: data.last_activity_at,
            expires_at: data.expires_at,
        })
    }

    /// Updates `last_activity_at` for an active, unlocked session. If the inactivity
    /// threshold has already been exceeded, locks the session instead of refreshing it.
    pub async fn touch_activity(
        pool: &PgPool,
        token: &str,
        clock: &dyn Clock,
    ) -> AppResult<TouchActivityResult> {
        let state = Self::get_session_state(pool, token, clock).await?;
        if state.is_locked {
            return Ok(TouchActivityResult {
                is_locked: true,
                last_activity_at: state.last_activity_at,
            });
        }

        let now = truncate_to_micros(clock.now());
        let token_hash = hash_session_token(token);
        sqlx::query("UPDATE sessions SET last_activity_at = $1 WHERE token_hash = $2")
            .bind(now)
            .bind(token_hash)
            .execute(pool)
            .await?;

        Ok(TouchActivityResult {
            is_locked: false,
            last_activity_at: now,
        })
    }

    /// Manually locks an active session and logs `LOCK`.
    pub async fn lock_session(pool: &PgPool, token: &str) -> AppResult<()> {
        let Some(data) = fetch_session_by_token(pool, token).await? else {
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Authentication required.",
            ));
        };

        if !data.is_locked {
            sqlx::query("UPDATE sessions SET is_locked = TRUE WHERE id = $1")
                .bind(data.session_id)
                .execute(pool)
                .await?;

            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::LOCK, &data.user.username)
                    .with_user(data.user.id, data.user.role)
                    .with_details(serde_json::json!({ "reason": "manual_lock" })),
            )
            .await?;
        }

        Ok(())
    }

    /// Unlocks a locked session by re-verifying the user's bcrypt password. Preserves the
    /// session token and updates `last_activity_at`. Logs `UNLOCK` or `LOGIN_FAILED`.
    pub async fn unlock_session(
        pool: &PgPool,
        token: &str,
        password: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let Some(data) = fetch_session_by_token(pool, token).await? else {
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Authentication required.",
            ));
        };

        if !data.user.is_active {
            sqlx::query("DELETE FROM sessions WHERE id = $1")
                .bind(data.session_id)
                .execute(pool)
                .await?;
            return Err(AppError::new(
                ErrorCode::AuthUnauthenticated,
                "Account has been deactivated.",
            ));
        }

        let now = truncate_to_micros(clock.now());
        if now >= data.expires_at {
            sqlx::query("DELETE FROM sessions WHERE id = $1")
                .bind(data.session_id)
                .execute(pool)
                .await?;
            return Err(AppError::new(
                ErrorCode::AuthSessionExpired,
                "Session has expired. Please log in again.",
            ));
        }

        let verified = verify_password(password, &data.password_hash)
            .await
            .unwrap_or(false);
        if !verified {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::LOGIN_FAILED, &data.user.username)
                    .with_user(data.user.id, data.user.role)
                    .with_details(serde_json::json!({ "reason": "unlock_invalid_password" })),
            )
            .await?;
            return Err(AppError::new(
                ErrorCode::AuthInvalidCredentials,
                "Incorrect password. Session remains locked.",
            ));
        }

        sqlx::query("UPDATE sessions SET is_locked = FALSE, last_activity_at = $1 WHERE id = $2")
            .bind(now)
            .bind(data.session_id)
            .execute(pool)
            .await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::UNLOCK, &data.user.username)
                .with_user(data.user.id, data.user.role)
                .with_details(serde_json::json!({ "sessionId": data.session_id })),
        )
        .await?;

        Ok(SessionInfo {
            session_token: token.to_string(),
            inactivity_timeout_mins: data.user.inactivity_timeout_mins,
            user: data.user,
            is_locked: false,
            last_activity_at: now,
            expires_at: data.expires_at,
        })
    }

    /// Strictly enforces backend RBAC (FR-1.2, FR-1.3). Validates session first; if the
    /// authenticated user's role does not match `required_role`, records an `AUTH_DENIED`
    /// audit event and returns `AppError::forbidden_role(action_name)`.
    pub async fn require_role(
        pool: &PgPool,
        token: &str,
        required_role: UserRole,
        action_name: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let session = Self::validate_session(pool, token, clock).await?;
        if session.user.role != required_role {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::AUTH_DENIED, &session.user.username)
                    .with_user(session.user.id, session.user.role)
                    .with_details(serde_json::json!({
                        "action": action_name,
                        "requiredRole": required_role.as_db_str(),
                        "actualRole": session.user.role.as_db_str()
                    })),
            )
            .await?;
            return Err(AppError::forbidden_role(action_name));
        }
        Ok(session)
    }

    /// Enforces the locked RBAC permission matrix by action name (`chat:send`, `case:create`,
    /// `admin:audit_view`, etc.), logging `AUTH_DENIED` on any forbidden attempt.
    pub async fn require_permission(
        pool: &PgPool,
        token: &str,
        action_name: &str,
        clock: &dyn Clock,
    ) -> AppResult<SessionInfo> {
        let session = Self::validate_session(pool, token, clock).await?;
        if !is_action_permitted(session.user.role, action_name) {
            AuditService::record_event(
                pool,
                AuditEventInput::new(event_types::AUTH_DENIED, &session.user.username)
                    .with_user(session.user.id, session.user.role)
                    .with_details(serde_json::json!({
                        "action": action_name,
                        "requiredRole": required_role_for_action(action_name).map(|r| r.as_db_str()),
                        "actualRole": session.user.role.as_db_str()
                    })),
            )
            .await?;
            return Err(AppError::forbidden_role(action_name));
        }
        Ok(session)
    }

    /// Admin-only: lists all local user accounts (without password hashes).
    pub async fn list_users(
        pool: &PgPool,
        token: &str,
        clock: &dyn Clock,
    ) -> AppResult<Vec<UserAccount>> {
        let _admin =
            Self::require_role(pool, token, UserRole::Admin, "admin:users_manage", clock).await?;

        let rows = sqlx::query(
            r#"
            SELECT id, username, full_name, badge_number, role, is_active,
                   inactivity_timeout_mins, created_at, last_login_at
            FROM users
            ORDER BY created_at ASC, username ASC
            "#,
        )
        .fetch_all(pool)
        .await?;

        let mut users = Vec::with_capacity(rows.len());
        for row in rows {
            users.push(map_user_account(&row)?);
        }
        Ok(users)
    }

    /// Admin-only: creates a new local IO or ADMIN user with bcrypt-hashed password
    /// and logs `USER_MANAGE`.
    pub async fn create_user(
        pool: &PgPool,
        token: &str,
        input: CreateUserInput,
        clock: &dyn Clock,
    ) -> AppResult<UserAccount> {
        let admin =
            Self::require_role(pool, token, UserRole::Admin, "admin:users_manage", clock).await?;

        let username = input.username.trim();
        if username.len() < USERNAME_MIN_LEN
            || username.len() > USERNAME_MAX_LEN
            || !username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        {
            return Err(AppError::validation(
                "username",
                format!(
                    "Username must be {USERNAME_MIN_LEN}-{USERNAME_MAX_LEN} chars (alphanumeric, _, -, .)."
                ),
            ));
        }

        let full_name = input.full_name.trim();
        if full_name.is_empty() {
            return Err(AppError::validation("fullName", "Full name is required."));
        }

        let timeout = input
            .inactivity_timeout_mins
            .unwrap_or(DEFAULT_INACTIVITY_TIMEOUT_MINS);
        if !(MIN_INACTIVITY_TIMEOUT_MINS..=MAX_INACTIVITY_TIMEOUT_MINS).contains(&timeout) {
            return Err(AppError::validation(
                "inactivityTimeoutMins",
                format!(
                    "Inactivity timeout must be between {MIN_INACTIVITY_TIMEOUT_MINS} and {MAX_INACTIVITY_TIMEOUT_MINS} minutes."
                ),
            ));
        }

        let password_hash = hash_password(&input.password).await?;
        let badge = input
            .badge_number
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let inserted = sqlx::query(
            r#"
            INSERT INTO users (
                username, full_name, badge_number, role, password_hash,
                is_active, inactivity_timeout_mins
            )
            VALUES ($1, $2, $3, $4, $5, TRUE, $6)
            RETURNING id, username, full_name, badge_number, role, is_active,
                      inactivity_timeout_mins, created_at, last_login_at
            "#,
        )
        .bind(username)
        .bind(full_name)
        .bind(badge)
        .bind(input.role.as_db_str())
        .bind(password_hash)
        .bind(timeout)
        .fetch_one(pool)
        .await
        .map_err(|err| map_unique_user_error(err, username))?;

        let created = map_user_account(&inserted)?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::USER_MANAGE, &admin.user.username)
                .with_user(admin.user.id, admin.user.role)
                .with_details(serde_json::json!({
                    "operation": "create_user",
                    "targetUserId": created.id,
                    "targetUsername": created.username,
                    "targetRole": created.role.as_db_str(),
                    "inactivityTimeoutMins": created.inactivity_timeout_mins
                })),
        )
        .await?;

        Ok(created)
    }

    /// Admin-only: updates a user's active status and/or inactivity timeout, revoking
    /// active sessions immediately upon deactivation, and logs `USER_MANAGE`.
    pub async fn update_user_status(
        pool: &PgPool,
        token: &str,
        user_id: Uuid,
        is_active: bool,
        inactivity_timeout_mins: Option<i32>,
        clock: &dyn Clock,
    ) -> AppResult<UserAccount> {
        let admin =
            Self::require_role(pool, token, UserRole::Admin, "admin:users_manage", clock).await?;

        if admin.user.id == user_id && !is_active {
            return Err(AppError::validation(
                "isActive",
                "Administrators cannot deactivate their own active account.",
            ));
        }

        if let Some(timeout) = inactivity_timeout_mins {
            if !(MIN_INACTIVITY_TIMEOUT_MINS..=MAX_INACTIVITY_TIMEOUT_MINS).contains(&timeout) {
                return Err(AppError::validation(
                    "inactivityTimeoutMins",
                    format!(
                        "Inactivity timeout must be between {MIN_INACTIVITY_TIMEOUT_MINS} and {MAX_INACTIVITY_TIMEOUT_MINS} minutes."
                    ),
                ));
            }
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET is_active = $1,
                inactivity_timeout_mins = COALESCE($2, inactivity_timeout_mins),
                updated_at = NOW()
            WHERE id = $3
            RETURNING id, username, full_name, badge_number, role, is_active,
                      inactivity_timeout_mins, created_at, last_login_at
            "#,
        )
        .bind(is_active)
        .bind(inactivity_timeout_mins)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;

        let Some(row) = row else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                "User account not found.",
            ));
        };

        let updated = map_user_account(&row)?;

        if !is_active {
            sqlx::query("DELETE FROM sessions WHERE user_id = $1")
                .bind(user_id)
                .execute(pool)
                .await?;
        }

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::USER_MANAGE, &admin.user.username)
                .with_user(admin.user.id, admin.user.role)
                .with_details(serde_json::json!({
                    "operation": "update_user_status",
                    "targetUserId": updated.id,
                    "targetUsername": updated.username,
                    "isActive": updated.is_active,
                    "inactivityTimeoutMins": updated.inactivity_timeout_mins
                })),
        )
        .await?;

        Ok(updated)
    }
}

async fn fetch_session_by_token(pool: &PgPool, token: &str) -> AppResult<Option<SessionRowData>> {
    if token.trim().is_empty() {
        return Ok(None);
    }
    let token_hash = hash_session_token(token);
    let row = sqlx::query(
        r#"
        SELECT s.id AS session_id, s.is_locked, s.last_activity_at, s.expires_at,
               u.id, u.username, u.full_name, u.badge_number, u.role, u.password_hash,
               u.is_active, u.inactivity_timeout_mins, u.created_at, u.last_login_at
        FROM sessions s
        JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1
        "#,
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?;

    match row {
        Some(r) => {
            let (user, password_hash) = map_user_with_hash(&r)?;
            Ok(Some(SessionRowData {
                session_id: r.try_get("session_id")?,
                is_locked: r.try_get("is_locked")?,
                last_activity_at: r.try_get("last_activity_at")?,
                expires_at: r.try_get("expires_at")?,
                password_hash,
                user,
            }))
        }
        None => Ok(None),
    }
}

fn map_user_account(row: &sqlx::postgres::PgRow) -> AppResult<UserAccount> {
    let role_str: String = row.try_get("role")?;
    let role = UserRole::from_db_str(&role_str).ok_or_else(|| {
        AppError::new(
            ErrorCode::DatabaseError,
            format!("Invalid role value in users table: {role_str}"),
        )
    })?;

    Ok(UserAccount {
        id: row.try_get("id")?,
        username: row.try_get("username")?,
        full_name: row.try_get("full_name")?,
        badge_number: row.try_get("badge_number")?,
        role,
        is_active: row.try_get("is_active")?,
        inactivity_timeout_mins: row.try_get("inactivity_timeout_mins")?,
        created_at: row.try_get("created_at")?,
        last_login_at: row.try_get("last_login_at")?,
    })
}

fn map_user_with_hash(row: &sqlx::postgres::PgRow) -> AppResult<(UserAccount, String)> {
    let user = map_user_account(row)?;
    let password_hash: String = row.try_get("password_hash")?;
    Ok((user, password_hash))
}

fn map_unique_user_error(err: sqlx::Error, username: &str) -> AppError {
    if let sqlx::Error::Database(ref db_err) = err {
        if db_err.code().as_deref() == Some("23505") {
            return AppError::new(
                ErrorCode::Conflict,
                format!("Username '{username}' already exists."),
            )
            .with_field("username");
        }
    }
    AppError::from(err)
}
