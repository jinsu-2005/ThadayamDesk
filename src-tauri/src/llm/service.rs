//! Modular LLM service trait, 11-tool strict read-only catalog, and grounded evidence context.
//! Satisfies FR-15.1 (modular provider abstraction), FR-15.3 (strict schema-validated read-only tools),
//! and FR-15.4 / FR-15.5 (grounded synthesis over case data only).

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

use crate::contracts::{
    BankTransactionRecord, CafRecord, CaseStatus, CdrRecord, CrossCaseMatch, EvidenceFileItem,
    IpdrRecord, LlmToolCallRecord, PatternIndicator, SourceCitation,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::language::SupportedLanguage;

/// Provider kind matching `model_releases.provider` and `shared/contracts/llm.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LlmProviderKind {
    Mock,
    Ollama,
    Gemini,
}

impl LlmProviderKind {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            Self::Mock => "MOCK",
            Self::Ollama => "OLLAMA",
            Self::Gemini => "GEMINI",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "MOCK" => Some(Self::Mock),
            "OLLAMA" => Some(Self::Ollama),
            "GEMINI" => Some(Self::Gemini),
            _ => None,
        }
    }
}

/// Metadata identifying the active LLM provider and version for audit logging (FR-15.2, FR-15.9).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProviderMetadata {
    pub model_name: String,
    pub version: String,
    pub provider: LlmProviderKind,
    pub license: String,
    pub sha256_hash: String,
    pub endpoint_url: String,
    pub num_ctx: i32,
    pub supports_tools: bool,
    pub supports_think_disable: bool,
}

impl LlmProviderMetadata {
    /// Combined version string recorded in `audit_logs.model_version` (FR-15.9).
    pub fn audit_version_tag(&self) -> String {
        format!("{}:{}", self.model_name, self.version)
    }
}

/// Schema definition of one read-only investigative LLM tool (Contract #8).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
}

/// The exact 11 strict, schema-validated read-only investigative tools exposed to the LLM.
/// Raw SQL execution and raw filesystem access are NEVER permitted.
pub const ALLOWED_LLM_TOOLS: [&str; 11] = [
    "query_cdr",
    "query_ipdr",
    "query_caf",
    "query_bank",
    "get_suspect_profile",
    "get_top_contacts",
    "detect_patterns",
    "get_cross_case_links",
    "get_case_summary",
    "suggest_next_steps",
    "prepare_document_request",
];

/// Forbidden argument keys that could indicate raw SQL or raw filesystem probing.
const FORBIDDEN_ARG_KEYS: [&str; 11] = [
    "sql",
    "raw_sql",
    "query_sql",
    "statement",
    "file_path",
    "filepath",
    "fs_path",
    "shell",
    "command",
    "exec",
    "bash",
];

pub struct LlmToolCatalog;

impl LlmToolCatalog {
    /// Returns the complete 11-tool read-only catalog with JSON Schemas.
    pub fn all_tools() -> Vec<LlmToolDefinition> {
        vec![
            LlmToolDefinition {
                name: "query_cdr".into(),
                description: "Query parsed Call Detail Records (CDR) for the active case by phone number, call type, night-only window, or date bounds.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "phoneNumber": { "type": "string" },
                        "callType": { "type": "string", "enum": ["IN", "OUT", "SMS_IN", "SMS_OUT", "CF", "OTHER"] },
                        "nightOnly": { "type": "boolean" },
                        "dateFrom": { "type": "string" },
                        "dateTo": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "query_ipdr".into(),
                description: "Query parsed Internet Protocol Detail Records (IPDR) for the active case by subscriber number, source/public IP, or date bounds.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "subscriberNumber": { "type": "string" },
                        "ipFilter": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "query_caf".into(),
                description: "Query Customer Acquisition Form (CAF) KYC records for the active case by phone number, subscriber name, or IMEI.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "phoneNumber": { "type": "string" },
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "query_bank".into(),
                description: "Query parsed bank statement transactions for the active case by account number, counterparty, transfer mode, or keyword.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "accountNumber": { "type": "string" },
                        "query": { "type": "string" },
                        "mode": { "type": "string", "enum": ["UPI", "IMPS", "NEFT", "RTGS", "ATM", "POS", "CHEQUE", "CASH", "OTHER"] },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "get_suspect_profile".into(),
                description: "Build a consolidated read-only investigative profile for a phone number within the active case (CDR, IPDR, CAF, bank links, indicators).".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "phoneNumber": { "type": "string" }
                    },
                    "required": ["phoneNumber"],
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "get_top_contacts".into(),
                description: "Compute top frequent contacts ranked by call count and duration in the active case's CDR records.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "phoneNumber": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "detect_patterns".into(),
                description: "Retrieve deterministic investigative pattern indicators (night activity, call forwarding, call-bank correlation, rapid transfers) for IO verification.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "category": { "type": "string" },
                        "callBankWindowMinutes": { "type": "integer", "minimum": 1, "maximum": 1440 }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "get_cross_case_links".into(),
                description: "List FR-2.4 shared indicators (phone, IMEI, bank account, name, IP) linking the active case with other cases owned by the same IO.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "indicatorType": { "type": "string", "enum": ["PHONE", "IMEI", "BANK_ACCOUNT", "NAME", "IP"] }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "get_case_summary".into(),
                description: "Retrieve active case metadata, evidence inventory status, parsed record counts, and grounded highlights.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "suggest_next_steps".into(),
                description: "Identify concrete investigative leads and missing data gaps (contacts lacking CAF, unparsed files, bank counterparties to trace) with source citations.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "focus": { "type": "string" }
                    },
                    "additionalProperties": false
                }),
            },
            LlmToolDefinition {
                name: "prepare_document_request".into(),
                description: "Prepare a structured template-driven document generation request (notice letter, report, or email draft) without directly modifying files.".into(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "category": { "type": "string", "enum": ["REPORT", "LETTER", "EMAIL_DRAFT"] },
                        "targetOrg": { "type": "string" },
                        "targetPhone": { "type": "string" },
                        "accountNumber": { "type": "string" },
                        "title": { "type": "string" },
                        "language": { "type": "string", "enum": ["en", "ta", "ta-en"] }
                    },
                    "required": ["category"],
                    "additionalProperties": false
                }),
            },
        ]
    }

    /// Validates that a tool invocation belongs strictly to the 11 read-only tools
    /// and contains no forbidden raw SQL or filesystem access keys.
    pub fn validate_tool_call(tool_name: &str, arguments: &Value) -> AppResult<()> {
        if !ALLOWED_LLM_TOOLS.contains(&tool_name) {
            return Err(AppError::new(
                ErrorCode::ValidationError,
                format!(
                    "Tool '{tool_name}' is not permitted. Only the 11 read-only investigative tools are allowed."
                ),
            )
            .with_ta(
                "அனுமதிக்கப்படாத கருவி அழைப்பு. படிக்க மட்டுமே அனுமதிக்கப்பட்ட 11 விசாரணை கருவிகள் மட்டுமே பயன்படுத்தப்படலாம்.",
            ));
        }

        let obj = arguments.as_object().ok_or_else(|| {
            AppError::validation("arguments", "Tool call arguments must be a JSON object.")
        })?;

        for key in obj.keys() {
            let lower = key.to_ascii_lowercase();
            if FORBIDDEN_ARG_KEYS.contains(&lower.as_str()) {
                return Err(AppError::validation(
                    key,
                    format!(
                        "Forbidden parameter '{key}': raw SQL and direct filesystem access are prohibited."
                    ),
                ));
            }
        }

        // Tool-specific required argument checks
        if tool_name == "get_suspect_profile" {
            let phone = obj
                .get("phoneNumber")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if phone.trim().is_empty() {
                return Err(AppError::validation(
                    "phoneNumber",
                    "get_suspect_profile requires a non-empty phoneNumber.",
                ));
            }
        }
        if tool_name == "prepare_document_request" {
            let cat = obj.get("category").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(cat, "REPORT" | "LETTER" | "EMAIL_DRAFT") {
                return Err(AppError::validation(
                    "category",
                    "prepare_document_request requires category in ['REPORT', 'LETTER', 'EMAIL_DRAFT'].",
                ));
            }
        }

        Ok(())
    }

    /// Converts the 11-tool catalog to Ollama `/api/chat` OpenAI-compatible tool JSON format.
    pub fn to_ollama_tools_json(tools: &[LlmToolDefinition]) -> Vec<Value> {
        tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters_schema
                    }
                })
            })
            .collect()
    }
}

/// Snapshot of active case metadata included in grounded LLM context.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseContextMetadata {
    pub case_id: Uuid,
    pub crime_number: String,
    pub incident_date: NaiveDate,
    pub police_station: String,
    pub district: String,
    pub description: String,
    pub status: CaseStatus,
}

/// Snapshot of an OCR extract page linked to an evidence file (FR-6.5).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrExtractSnapshot {
    pub id: Uuid,
    pub case_id: Uuid,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub sha256_hash: String,
    pub page_number: i32,
    pub extracted_text: String,
    pub confidence_score: f32,
    pub label: String,
}

/// Case-scoped grounded evidence context supplied to the LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseEvidenceContext {
    pub case_meta: CaseContextMetadata,
    pub evidence_files: Vec<EvidenceFileItem>,
    pub file_hashes: HashMap<Uuid, String>,
    pub cdr_records: Vec<CdrRecord>,
    pub ipdr_records: Vec<IpdrRecord>,
    pub caf_records: Vec<CafRecord>,
    pub bank_transactions: Vec<BankTransactionRecord>,
    pub ocr_extracts: Vec<OcrExtractSnapshot>,
    pub cross_case_matches: Vec<CrossCaseMatch>,
    pub pattern_indicators: Vec<PatternIndicator>,
}

impl CaseEvidenceContext {
    /// Looks up the SHA-256 hash for an evidence file ID.
    pub fn hash_for_file(&self, evidence_file_id: Uuid) -> String {
        self.file_hashes
            .get(&evidence_file_id)
            .cloned()
            .or_else(|| {
                self.evidence_files
                    .iter()
                    .find(|f| f.id == evidence_file_id)
                    .map(|f| f.sha256_hash.clone())
            })
            .unwrap_or_else(|| "0".repeat(64))
    }

    /// Returns true if the context contains at least one parsed or OCR-extracted record.
    pub fn has_any_records(&self) -> bool {
        !self.cdr_records.is_empty()
            || !self.ipdr_records.is_empty()
            || !self.caf_records.is_empty()
            || !self.bank_transactions.is_empty()
            || !self.ocr_extracts.is_empty()
            || !self.cross_case_matches.is_empty()
    }
}

/// One prior conversation turn belonging strictly to the active case.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationTurn {
    pub role: String,
    pub language: SupportedLanguage,
    pub content: String,
    pub citations: Vec<SourceCitation>,
    pub created_at: DateTime<Utc>,
}

/// Complete request passed to an `LlmService` implementation.
#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub case_id: Uuid,
    pub user_message: String,
    pub preferred_language: Option<SupportedLanguage>,
    pub detected_language: SupportedLanguage,
    pub system_prompt: String,
    pub history: Vec<ConversationTurn>,
    pub summaries: Vec<String>,
    pub evidence_context: CaseEvidenceContext,
    pub available_tools: Vec<LlmToolDefinition>,
}

/// Structured output returned by an `LlmService` implementation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmResponse {
    pub content: String,
    pub language: SupportedLanguage,
    pub citations: Vec<SourceCitation>,
    pub tool_calls: Vec<LlmToolCallRecord>,
    pub is_legal_advisory: bool,
    pub is_refusal: bool,
    pub is_ocr_sourced: bool,
    pub ocr_confidence: Option<f32>,
    pub model_name: String,
    pub model_version: String,
}

/// Modular local LLM service trait (FR-15.1).
/// Allows hot-swapping between the deterministic Mock provider and local Ollama (`bonsai-2:9b`).
#[async_trait]
pub trait LlmService: Send + Sync {
    fn provider_info(&self) -> LlmProviderMetadata;

    async fn generate(&self, req: LlmRequest) -> AppResult<LlmResponse>;

    async fn generate_stream(
        &self,
        req: LlmRequest,
        on_chunk: Box<dyn Fn(String) + Send + Sync>,
    ) -> AppResult<LlmResponse>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_exact_eleven_read_only_tools() {
        let tools = LlmToolCatalog::all_tools();
        assert_eq!(tools.len(), 11);
        for name in ALLOWED_LLM_TOOLS {
            assert!(tools.iter().any(|t| t.name == name), "missing tool {name}");
        }
    }

    #[test]
    fn rejects_raw_sql_and_unknown_tools() {
        let err = LlmToolCatalog::validate_tool_call("run_sql", &json!({"sql": "SELECT 1"}));
        assert!(err.is_err());

        let err2 = LlmToolCatalog::validate_tool_call("query_cdr", &json!({"sql": "DROP TABLE"}));
        assert!(err2.is_err());

        let err3 =
            LlmToolCatalog::validate_tool_call("query_caf", &json!({"file_path": "/etc/passwd"}));
        assert!(err3.is_err());

        let ok =
            LlmToolCatalog::validate_tool_call("query_cdr", &json!({"phoneNumber": "9876543210"}));
        assert!(ok.is_ok());
    }
}
