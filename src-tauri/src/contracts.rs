//! Rust mirror of locked `shared/contracts/` types.
//! Owned exclusively by the Lead Orchestrator Agent.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MANDATORY_REPORT_DISCLAIMER: &str =
    "This document is a processed extract. Original files are preserved unaltered.";
pub const MANDATORY_LEGAL_ADVISORY_DISCLAIMER: &str =
    "Advisory only — subject to verification by the Legal Cell.";
pub const MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA: &str =
    "ஆலோசனை மட்டுமே — சட்டப் பிரிவின் (Legal Cell) சரிபார்ப்புக்கு உட்பட்டது.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UserRole {
    Io,
    Admin,
}

impl UserRole {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            UserRole::Io => "IO",
            UserRole::Admin => "ADMIN",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "IO" => Some(UserRole::Io),
            "ADMIN" => Some(UserRole::Admin),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAccount {
    pub id: Uuid,
    pub username: String,
    pub full_name: String,
    pub badge_number: Option<String>,
    pub role: UserRole,
    pub is_active: bool,
    pub inactivity_timeout_mins: i32,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_token: String,
    pub user: UserAccount,
    pub is_locked: bool,
    pub inactivity_timeout_mins: i32,
    pub last_activity_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CaseStatus {
    Open,
    InProgress,
    UnderReview,
    Closed,
}

impl CaseStatus {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            CaseStatus::Open => "OPEN",
            CaseStatus::InProgress => "IN_PROGRESS",
            CaseStatus::UnderReview => "UNDER_REVIEW",
            CaseStatus::Closed => "CLOSED",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(CaseStatus::Open),
            "IN_PROGRESS" => Some(CaseStatus::InProgress),
            "UNDER_REVIEW" => Some(CaseStatus::UnderReview),
            "CLOSED" => Some(CaseStatus::Closed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceFileFormat {
    Csv,
    Xlsx,
    Xls,
    PdfNative,
    PdfScanned,
    Image,
    Text,
    Unsupported,
}

impl EvidenceFileFormat {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Xlsx => "XLSX",
            Self::Xls => "XLS",
            Self::PdfNative => "PDF_NATIVE",
            Self::PdfScanned => "PDF_SCANNED",
            Self::Image => "IMAGE",
            Self::Text => "TEXT",
            Self::Unsupported => "UNSUPPORTED",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "CSV" => Self::Csv,
            "XLSX" => Self::Xlsx,
            "XLS" => Self::Xls,
            "PDF_NATIVE" => Self::PdfNative,
            "PDF_SCANNED" => Self::PdfScanned,
            "IMAGE" => Self::Image,
            "TEXT" => Self::Text,
            _ => Self::Unsupported,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceRecordType {
    Cdr,
    Ipdr,
    Caf,
    BankStatement,
    Other,
}

impl EvidenceRecordType {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            Self::Cdr => "CDR",
            Self::Ipdr => "IPDR",
            Self::Caf => "CAF",
            Self::BankStatement => "BANK_STATEMENT",
            Self::Other => "OTHER",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "CDR" => Self::Cdr,
            "IPDR" => Self::Ipdr,
            "CAF" => Self::Caf,
            "BANK_STATEMENT" => Self::BankStatement,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceFileStatus {
    Ready,
    Parsing,
    Parsed,
    NeedsOcr,
    OcrDone,
    Unsupported,
    Error,
}

impl EvidenceFileStatus {
    pub fn as_db_str(&self) -> &'static str {
        match self {
            Self::Ready => "READY",
            Self::Parsing => "PARSING",
            Self::Parsed => "PARSED",
            Self::NeedsOcr => "NEEDS_OCR",
            Self::OcrDone => "OCR_DONE",
            Self::Unsupported => "UNSUPPORTED",
            Self::Error => "ERROR",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "READY" => Self::Ready,
            "PARSING" => Self::Parsing,
            "PARSED" => Self::Parsed,
            "NEEDS_OCR" => Self::NeedsOcr,
            "OCR_DONE" => Self::OcrDone,
            "UNSUPPORTED" => Self::Unsupported,
            _ => Self::Error,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseSummary {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub crime_number: String,
    pub incident_date: NaiveDate,
    pub police_station: String,
    pub district: String,
    pub description: String,
    pub status: CaseStatus,
    pub evidence_folder_path: Option<String>,
    pub output_folder_path: String,
    pub evidence_count: i64,
    pub parsed_count: i64,
    pub cross_case_link_count: i64,
    pub last_activity_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCaseInput {
    pub crime_number: String,
    pub incident_date: NaiveDate,
    pub police_station: String,
    pub district: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceFileItem {
    pub id: Uuid,
    pub case_id: Uuid,
    pub file_name: String,
    pub relative_path: String,
    pub absolute_path: String,
    pub file_size_bytes: i64,
    pub sha256_hash: String,
    pub file_format: EvidenceFileFormat,
    pub detected_record_type: EvidenceRecordType,
    pub confirmed_record_type: EvidenceRecordType,
    pub status: EvidenceFileStatus,
    pub skip_reason: Option<String>,
    pub rows_read: i32,
    pub rows_imported: i32,
    pub rows_rejected: i32,
    pub warnings: Vec<String>,
    pub first_read_at: DateTime<Utc>,
    pub last_parsed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScanResult {
    pub case_id: Uuid,
    pub folder_path: String,
    pub scanned_at: DateTime<Utc>,
    pub total_files: usize,
    pub ready_count: usize,
    pub needs_ocr_count: usize,
    pub unsupported_count: usize,
    pub excluded_output_folder_skipped: bool,
    pub files: Vec<EvidenceFileItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityVerificationItem {
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
    pub verified: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCitation {
    pub citation_id: String,
    pub case_id: Uuid,
    pub crime_number: String,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub sha256_hash: String,
    pub record_type: EvidenceRecordType,
    pub record_table: String,
    pub record_id: i64,
    pub location: String,
    pub snippet: String,
    pub is_cross_case: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_ocr_extract: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_confidence: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedRowInfo {
    pub row_number: i32,
    pub raw_excerpt: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileParseSummary {
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub record_type: EvidenceRecordType,
    pub sha256_hash: String,
    pub rows_read: i32,
    pub rows_imported: i32,
    pub rows_duplicate: i32,
    pub rows_rejected: i32,
    pub warnings: Vec<String>,
    pub rejected_rows: Vec<RejectedRowInfo>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchParseResult {
    pub job_id: Uuid,
    pub case_id: Uuid,
    pub status: String,
    pub summaries: Vec<FileParseSummary>,
    pub total_rows_read: i32,
    pub total_rows_imported: i32,
    pub total_rows_rejected: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdrRecord {
    pub id: i64,
    pub case_id: Uuid,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub source_row_number: i32,
    pub calling_number: String,
    pub called_number: String,
    pub call_timestamp: DateTime<Utc>,
    pub duration_seconds: i32,
    pub call_type: String,
    pub imei: Option<String>,
    pub imsi: Option<String>,
    pub cell_id: Option<String>,
    pub tower_location: Option<String>,
    pub operator: Option<String>,
    pub raw_calling_number: String,
    pub raw_called_number: String,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpdrRecord {
    pub id: i64,
    pub case_id: Uuid,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub source_row_number: i32,
    pub subscriber_number: Option<String>,
    pub source_ip: String,
    pub source_port: Option<i32>,
    pub destination_ip: String,
    pub destination_port: Option<i32>,
    pub public_ip: Option<String>,
    pub public_port: Option<i32>,
    pub nat_type: Option<String>,
    pub session_start: DateTime<Utc>,
    pub session_end: Option<DateTime<Utc>>,
    pub data_volume_bytes: Option<i64>,
    pub imei: Option<String>,
    pub cell_id: Option<String>,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CafRecord {
    pub id: i64,
    pub case_id: Uuid,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub source_row_or_page: String,
    pub phone_number: String,
    pub subscriber_name: Option<String>,
    pub father_or_spouse_name: Option<String>,
    pub date_of_birth: Option<String>,
    pub address: Option<String>,
    pub id_type: Option<String>,
    pub id_number: Option<String>,
    pub sim_iccid: Option<String>,
    pub imei_at_activation: Option<String>,
    pub activation_date: Option<String>,
    pub operator: Option<String>,
    pub circle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankTransactionRecord {
    pub id: i64,
    pub case_id: Uuid,
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub source_row_or_page: String,
    pub account_number: Option<String>,
    pub bank_name: Option<String>,
    pub txn_date: DateTime<Utc>,
    pub narration: String,
    pub debit_amount: Option<f64>,
    pub credit_amount: Option<f64>,
    pub balance_amount: Option<f64>,
    pub mode: Option<String>,
    pub counterparty: Option<String>,
    pub reference_number: Option<String>,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossCaseMatch {
    pub indicator_type: String,
    pub normalized_value: String,
    pub source_case_id: Uuid,
    pub source_crime_number: String,
    pub source_citation: SourceCitation,
    pub matched_case_id: Uuid,
    pub matched_crime_number: String,
    pub matched_citation: SourceCitation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopContactStat {
    pub phone_number: String,
    pub total_calls: i64,
    pub incoming_calls: i64,
    pub outgoing_calls: i64,
    pub total_duration_seconds: i64,
    pub first_contact_at: DateTime<Utc>,
    pub last_contact_at: DateTime<Utc>,
    pub citations: Vec<SourceCitation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternIndicator {
    pub id: String,
    pub category: String,
    pub severity: String,
    pub title: String,
    pub title_ta: String,
    pub description: String,
    pub description_ta: String,
    pub disclaimer: String,
    pub citations: Vec<SourceCitation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuspectNumberProfile {
    pub phone_number: String,
    pub total_cdr_count: i64,
    pub total_ipdr_count: i64,
    pub total_duration_seconds: i64,
    pub unique_contacts: i64,
    pub repeat_contacts: i64,
    pub caf_records: Vec<CafRecord>,
    pub top_contacts: Vec<TopContactStat>,
    pub linked_bank_transactions: Vec<BankTransactionRecord>,
    pub indicators: Vec<PatternIndicator>,
    pub cross_case_matches: Vec<CrossCaseMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInspectionPayload {
    pub citation: SourceCitation,
    pub raw_fields: serde_json::Map<String, serde_json::Value>,
    pub neighboring_row_summary: String,
    pub file_size_bytes: i64,
    pub first_read_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEventRecord {
    pub id: i64,
    pub event_id: Uuid,
    pub event_type: String,
    pub user_id: Option<Uuid>,
    pub username: String,
    pub user_role: Option<UserRole>,
    pub computer_name: String,
    pub case_id: Option<Uuid>,
    pub source_file_ref: Option<String>,
    pub model_version: Option<String>,
    pub details: serde_json::Value,
    pub prev_entry_hash: String,
    pub entry_hash: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditQueryFilter {
    pub event_type: Option<String>,
    pub username: Option<String>,
    pub case_id: Option<Uuid>,
    pub from_iso: Option<DateTime<Utc>>,
    pub to_iso: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditExportResult {
    pub export_path: String,
    pub format: String,
    pub record_count: usize,
    pub sha256_hash: String,
    pub chain_verified: bool,
    pub exported_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnonymisedExportResult {
    pub export_path: String,
    pub case_count: usize,
    pub redacted_field_count: usize,
    pub sha256_hash: String,
    pub exported_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmToolCallRecord {
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub result_row_count: usize,
    pub execution_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessageItem {
    pub id: Uuid,
    pub case_id: Uuid,
    pub role: String,
    pub language: String,
    pub content: String,
    pub citations: Vec<SourceCitation>,
    pub tool_calls: Vec<LlmToolCallRecord>,
    pub is_legal_advisory: bool,
    pub is_refusal: bool,
    pub is_ocr_sourced: bool,
    pub ocr_confidence: Option<f32>,
    pub model_name: Option<String>,
    pub model_version: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendChatRequest {
    pub case_id: Uuid,
    pub message: String,
    pub preferred_language: Option<String>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReleaseInfo {
    pub id: Uuid,
    pub model_name: String,
    pub version: String,
    pub provider: String,
    pub license: String,
    pub sha256_hash: String,
    pub is_active: bool,
    pub endpoint_url: String,
    pub num_ctx: i32,
    pub supports_tools: bool,
    pub supports_think_disable: bool,
    pub installed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTemplateItem {
    pub id: Uuid,
    pub name: String,
    pub category: String,
    pub target_org: Option<String>,
    pub language: String,
    pub template_body: String,
    pub placeholders: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTemplateInput {
    pub name: String,
    pub category: String,
    pub target_org: Option<String>,
    pub language: String,
    pub template_body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceFileHashEntry {
    pub evidence_file_id: Uuid,
    pub file_name: String,
    pub sha256_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateDocumentInput {
    pub case_id: Uuid,
    pub template_id: Option<Uuid>,
    pub ad_hoc_template_name: Option<String>,
    pub ad_hoc_template_body: Option<String>,
    pub category: String,
    pub formats: Vec<String>,
    pub title: String,
    pub field_overrides: std::collections::HashMap<String, String>,
    pub source_file_ids: Option<Vec<Uuid>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedDocumentItem {
    pub id: Uuid,
    pub case_id: Uuid,
    pub template_id: Option<Uuid>,
    pub doc_type: String,
    pub format: String,
    pub title: String,
    pub version: i32,
    pub file_path: String,
    pub sha256_hash: String,
    pub source_file_hashes: Vec<SourceFileHashEntry>,
    pub disclaimer_included: bool,
    pub generated_by_username: String,
    pub model_name: String,
    pub model_version: String,
    pub preview_text: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum GenerateDocumentResult {
    #[serde(rename = "GENERATED", rename_all = "camelCase")]
    Generated {
        documents: Vec<GeneratedDocumentItem>,
    },
    #[serde(rename = "MISSING_FIELDS", rename_all = "camelCase")]
    MissingFields {
        missing_fields: Vec<String>,
        prompt_message: String,
        prompt_message_ta: String,
    },
}
