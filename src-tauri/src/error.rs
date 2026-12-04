use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Contract #10: Standard Error Codes & Serialized Error Envelope
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    AuthInvalidCredentials,
    AuthUnauthenticated,
    AuthSessionLocked,
    AuthSessionExpired,
    AuthForbiddenRole,
    ValidationError,
    NotFound,
    Conflict,
    EvidenceReadOnlyViolation,
    EvidenceFolderInvalid,
    EvidenceHashMismatch,
    ParseError,
    UnsupportedFile,
    AuditAppendOnlyViolation,
    LlmProviderError,
    LlmCitationValidationFailed,
    DocumentMissingFields,
    DocumentGenerationFailed,
    DatabaseError,
    InternalError,
}

#[derive(Debug, Clone, Serialize, Deserialize, Error)]
#[error("{code:?}: {message}")]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_ta: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            message_ta: None,
            field: None,
            details: None,
        }
    }

    pub fn with_ta(mut self, message_ta: impl Into<String>) -> Self {
        self.message_ta = Some(message_ta.into());
        self
    }

    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn forbidden_role(action: &str) -> Self {
        Self::new(
            ErrorCode::AuthForbiddenRole,
            format!("Role is not permitted to perform action '{action}' (FR-1.3)."),
        )
        .with_ta("இந்தச் செயலைச் செய்ய உங்கள் பயனர் பங்கிற்கு அனுமதி இல்லை (FR-1.3).")
    }

    pub fn validation(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ValidationError, message).with_field(field)
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        let msg = err.to_string();
        if msg.contains("FR-13.2 violation") {
            return Self::new(
                ErrorCode::AuditAppendOnlyViolation,
                "Audit log is strictly append-only; modification or deletion is forbidden.",
            );
        }
        Self::new(
            ErrorCode::DatabaseError,
            "A local database operation failed. Check application diagnostics.",
        )
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::new(ErrorCode::InternalError, format!("Local I/O error: {err}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;
