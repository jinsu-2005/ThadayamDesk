//! Case-isolated PostgreSQL chat persistence, automatic context summarization,
//! grounded evidence loading, model release registry, and FR-15.9 audit logging.
//! Strictly filters EVERY query by `WHERE case_id = $1` (FR-11.1, FR-11.2, FR-11.3).

use chrono::{DateTime, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use uuid::Uuid;

use crate::contracts::{
    BankTransactionRecord, CafRecord, CaseStatus, CdrRecord, ChatMessageItem, CrossCaseMatch,
    EvidenceFileFormat, EvidenceFileItem, EvidenceFileStatus, EvidenceRecordType, IpdrRecord,
    LlmToolCallRecord, ModelReleaseInfo, PatternIndicator, SendChatRequest, SourceCitation,
    UserRole,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::guardrails::{is_legal_advice_requested, validate_and_enforce_guardrails};
use crate::llm::language::{detect_language, SupportedLanguage};
use crate::llm::prompts::build_system_prompt;
use crate::llm::service::{
    CaseContextMetadata, CaseEvidenceContext, ConversationTurn, LlmRequest, LlmService,
    LlmToolCatalog, OcrExtractSnapshot,
};

/// Default context token budget for chat history before auto-summarization triggers (FR-11.2).
pub const DEFAULT_CHAT_TOKEN_BUDGET: usize = 2400;
/// Number of most recent turns retained verbatim after creating a summary.
pub const DEFAULT_KEEP_RECENT_TURNS: usize = 6;

/// Authenticated actor invoking chat operations (always `UserRole::Io` in production).
#[derive(Debug, Clone)]
pub struct ChatActor {
    pub user_id: Uuid,
    pub username: String,
    pub role: UserRole,
}

/// Stored conversation summary row from `chat_summaries`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummaryRecord {
    pub id: Uuid,
    pub case_id: Uuid,
    pub covered_up_to_message_id: Uuid,
    pub summary_text: String,
    pub token_estimate: i32,
    pub created_at: DateTime<Utc>,
}

/// Estimates token count conservatively (~4 chars per token + turn framing overhead).
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() / 4).saturating_add(12)
}

/// Appends a tamper-evident hash-chained audit entry to `audit_logs` (FR-13.1, FR-15.9).
pub async fn append_audit_event(
    pool: &PgPool,
    event_type: &str,
    user_id: Option<Uuid>,
    username: &str,
    user_role: Option<UserRole>,
    case_id: Option<Uuid>,
    source_file_ref: Option<&str>,
    model_version: Option<&str>,
    details: Value,
) -> AppResult<Uuid> {
    let mut tx = pool.begin().await?;
    // Serialize hash-chain appends within Postgres to prevent chain forks under concurrency.
    sqlx::query("SELECT pg_advisory_xact_lock(70420013)")
        .execute(&mut *tx)
        .await?;

    let prev_hash: String =
        sqlx::query_scalar("SELECT entry_hash FROM audit_logs ORDER BY id DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_else(|| "0".repeat(64));

    let event_id = Uuid::new_v4();
    let created_at = Utc::now();
    let computer_name = hostname::get()
        .ok()
        .and_then(|os| os.into_string().ok())
        .unwrap_or_else(|| "localhost".to_string());

    let canonical = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        prev_hash,
        event_id,
        event_type,
        username,
        computer_name,
        case_id.map(|u| u.to_string()).unwrap_or_default(),
        source_file_ref.unwrap_or_default(),
        model_version.unwrap_or_default(),
        details,
        created_at.to_rfc3339()
    );
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    let entry_hash = hex::encode(hasher.finalize());

    sqlx::query(
        r#"
        INSERT INTO audit_logs (
            event_id, event_type, user_id, username, user_role, computer_name,
            case_id, source_file_ref, model_version, details_json,
            prev_entry_hash, entry_hash, created_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
        "#,
    )
    .bind(event_id)
    .bind(event_type)
    .bind(user_id)
    .bind(username)
    .bind(user_role.map(|r| r.as_db_str()))
    .bind(&computer_name)
    .bind(case_id)
    .bind(source_file_ref)
    .bind(model_version)
    .bind(&details)
    .bind(&prev_hash)
    .bind(&entry_hash)
    .bind(created_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(event_id)
}

/// Orchestrates case-isolated chat persistence, evidence loading, LLM inference, and summarization.
pub struct ChatOrchestrator;

impl ChatOrchestrator {
    /// Loads the complete grounded evidence snapshot strictly for `case_id`
    /// (plus FR-2.4 linked cross-case matches owned by the same IO).
    pub async fn load_case_evidence_context(
        pool: &PgPool,
        case_id: Uuid,
    ) -> AppResult<CaseEvidenceContext> {
        let case_row = sqlx::query(
            r#"
            SELECT id, owner_user_id, crime_number, incident_date, police_station,
                   district, description, status
            FROM cases
            WHERE id = $1
            "#,
        )
        .bind(case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| {
            AppError::new(ErrorCode::NotFound, format!("Case '{case_id}' not found."))
                .with_ta("வழக்கு காணப்படவில்லை.")
        })?;

        let owner_user_id: Uuid = case_row.get("owner_user_id");
        let crime_number: String = case_row.get("crime_number");
        let incident_date: NaiveDate = case_row.get("incident_date");
        let police_station: String = case_row.get("police_station");
        let district: String = case_row.get("district");
        let description: String = case_row.get("description");
        let status_str: String = case_row.get("status");
        let status = CaseStatus::from_db_str(&status_str).unwrap_or(CaseStatus::Open);

        let case_meta = CaseContextMetadata {
            case_id,
            crime_number: crime_number.clone(),
            incident_date,
            police_station,
            district,
            description,
            status,
        };

        // Load evidence files strictly for this case
        let file_rows = sqlx::query(
            r#"
            SELECT id, case_id, file_name, relative_path, absolute_path, file_size_bytes,
                   sha256_hash, file_format, detected_record_type, confirmed_record_type,
                   status, skip_reason, rows_read, rows_imported, rows_rejected,
                   warnings_json, first_read_at, last_parsed_at
            FROM evidence_files
            WHERE case_id = $1
            ORDER BY file_name ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut evidence_files = Vec::with_capacity(file_rows.len());
        let mut file_hashes = HashMap::new();
        let mut file_names = HashMap::new();

        for row in file_rows {
            let id: Uuid = row.get("id");
            let file_name: String = row.get("file_name");
            let sha256_hash: String = row.get("sha256_hash");
            let warnings_val: Value = row.get("warnings_json");
            let warnings: Vec<String> = serde_json::from_value(warnings_val).unwrap_or_default();

            file_hashes.insert(id, sha256_hash.clone());
            file_names.insert(id, file_name.clone());

            evidence_files.push(EvidenceFileItem {
                id,
                case_id: row.get("case_id"),
                file_name,
                relative_path: row.get("relative_path"),
                absolute_path: row.get("absolute_path"),
                file_size_bytes: row.get("file_size_bytes"),
                sha256_hash,
                file_format: EvidenceFileFormat::from_db_str(row.get("file_format")),
                detected_record_type: EvidenceRecordType::from_db_str(
                    row.get("detected_record_type"),
                ),
                confirmed_record_type: EvidenceRecordType::from_db_str(
                    row.get("confirmed_record_type"),
                ),
                status: EvidenceFileStatus::from_db_str(row.get("status")),
                skip_reason: row.get("skip_reason"),
                rows_read: row.get("rows_read"),
                rows_imported: row.get("rows_imported"),
                rows_rejected: row.get("rows_rejected"),
                warnings,
                first_read_at: row.get("first_read_at"),
                last_parsed_at: row.get("last_parsed_at"),
            });
        }

        // Load CDR records strictly WHERE case_id = $1
        let cdr_rows = sqlx::query(
            r#"
            SELECT c.id, c.case_id, c.evidence_file_id, e.file_name, c.source_row_number,
                   c.calling_number, c.called_number, c.call_timestamp, c.duration_seconds,
                   c.call_type, c.imei, c.imsi, c.cell_id, c.tower_location, c.operator,
                   c.raw_calling_number, c.raw_called_number, c.is_duplicate
            FROM cdr_records c
            JOIN evidence_files e ON e.id = c.evidence_file_id
            WHERE c.case_id = $1
            ORDER BY c.call_timestamp DESC
            LIMIT 500
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let cdr_records: Vec<CdrRecord> = cdr_rows
            .into_iter()
            .map(|r| CdrRecord {
                id: r.get("id"),
                case_id: r.get("case_id"),
                evidence_file_id: r.get("evidence_file_id"),
                file_name: r.get("file_name"),
                source_row_number: r.get("source_row_number"),
                calling_number: r.get("calling_number"),
                called_number: r.get("called_number"),
                call_timestamp: r.get("call_timestamp"),
                duration_seconds: r.get("duration_seconds"),
                call_type: r.get("call_type"),
                imei: r.get("imei"),
                imsi: r.get("imsi"),
                cell_id: r.get("cell_id"),
                tower_location: r.get("tower_location"),
                operator: r.get("operator"),
                raw_calling_number: r.get("raw_calling_number"),
                raw_called_number: r.get("raw_called_number"),
                is_duplicate: r.get("is_duplicate"),
            })
            .collect();

        // Load IPDR records strictly WHERE case_id = $1
        let ipdr_rows = sqlx::query(
            r#"
            SELECT i.id, i.case_id, i.evidence_file_id, e.file_name, i.source_row_number,
                   i.subscriber_number, i.source_ip, i.source_port, i.destination_ip,
                   i.destination_port, i.public_ip, i.public_port, i.nat_type,
                   i.session_start, i.session_end, i.data_volume_bytes, i.imei,
                   i.cell_id, i.is_duplicate
            FROM ipdr_records i
            JOIN evidence_files e ON e.id = i.evidence_file_id
            WHERE i.case_id = $1
            ORDER BY i.session_start DESC
            LIMIT 300
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let ipdr_records: Vec<IpdrRecord> = ipdr_rows
            .into_iter()
            .map(|r| IpdrRecord {
                id: r.get("id"),
                case_id: r.get("case_id"),
                evidence_file_id: r.get("evidence_file_id"),
                file_name: r.get("file_name"),
                source_row_number: r.get("source_row_number"),
                subscriber_number: r.get("subscriber_number"),
                source_ip: r.get("source_ip"),
                source_port: r.get("source_port"),
                destination_ip: r.get("destination_ip"),
                destination_port: r.get("destination_port"),
                public_ip: r.get("public_ip"),
                public_port: r.get("public_port"),
                nat_type: r.get("nat_type"),
                session_start: r.get("session_start"),
                session_end: r.get("session_end"),
                data_volume_bytes: r.get("data_volume_bytes"),
                imei: r.get("imei"),
                cell_id: r.get("cell_id"),
                is_duplicate: r.get("is_duplicate"),
            })
            .collect();

        // Load CAF records strictly WHERE case_id = $1
        let caf_rows = sqlx::query(
            r#"
            SELECT c.id, c.case_id, c.evidence_file_id, e.file_name, c.source_row_or_page,
                   c.phone_number, c.subscriber_name, c.father_or_spouse_name, c.date_of_birth,
                   c.address, c.id_type, c.id_number, c.sim_iccid, c.imei_at_activation,
                   c.activation_date, c.operator, c.circle
            FROM caf_records c
            JOIN evidence_files e ON e.id = c.evidence_file_id
            WHERE c.case_id = $1
            ORDER BY c.id ASC
            LIMIT 200
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let caf_records: Vec<CafRecord> = caf_rows
            .into_iter()
            .map(|r| CafRecord {
                id: r.get("id"),
                case_id: r.get("case_id"),
                evidence_file_id: r.get("evidence_file_id"),
                file_name: r.get("file_name"),
                source_row_or_page: r.get("source_row_or_page"),
                phone_number: r.get("phone_number"),
                subscriber_name: r.get("subscriber_name"),
                father_or_spouse_name: r.get("father_or_spouse_name"),
                date_of_birth: r.get("date_of_birth"),
                address: r.get("address"),
                id_type: r.get("id_type"),
                id_number: r.get("id_number"),
                sim_iccid: r.get("sim_iccid"),
                imei_at_activation: r.get("imei_at_activation"),
                activation_date: r.get("activation_date"),
                operator: r.get("operator"),
                circle: r.get("circle"),
            })
            .collect();

        // Load Bank Transactions strictly WHERE case_id = $1
        let bank_rows = sqlx::query(
            r#"
            SELECT b.id, b.case_id, b.evidence_file_id, e.file_name, b.source_row_or_page,
                   b.account_number, b.bank_name, b.txn_date, b.narration,
                   b.debit_amount::DOUBLE PRECISION AS debit_amount,
                   b.credit_amount::DOUBLE PRECISION AS credit_amount,
                   b.balance_amount::DOUBLE PRECISION AS balance_amount,
                   b.mode, b.counterparty, b.reference_number, b.is_duplicate
            FROM bank_transactions b
            JOIN evidence_files e ON e.id = b.evidence_file_id
            WHERE b.case_id = $1
            ORDER BY b.txn_date DESC
            LIMIT 300
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let bank_transactions: Vec<BankTransactionRecord> = bank_rows
            .into_iter()
            .map(|r| BankTransactionRecord {
                id: r.get("id"),
                case_id: r.get("case_id"),
                evidence_file_id: r.get("evidence_file_id"),
                file_name: r.get("file_name"),
                source_row_or_page: r.get("source_row_or_page"),
                account_number: r.get("account_number"),
                bank_name: r.get("bank_name"),
                txn_date: r.get("txn_date"),
                narration: r.get("narration"),
                debit_amount: r.get("debit_amount"),
                credit_amount: r.get("credit_amount"),
                balance_amount: r.get("balance_amount"),
                mode: r.get("mode"),
                counterparty: r.get("counterparty"),
                reference_number: r.get("reference_number"),
                is_duplicate: r.get("is_duplicate"),
            })
            .collect();

        // Load OCR extracts strictly WHERE case_id = $1
        let ocr_rows = sqlx::query(
            r#"
            SELECT o.id, o.case_id, o.evidence_file_id, e.file_name, e.sha256_hash,
                   o.page_number, o.extracted_text, o.confidence_score, o.label
            FROM ocr_extracts o
            JOIN evidence_files e ON e.id = o.evidence_file_id
            WHERE o.case_id = $1
            ORDER BY o.page_number ASC
            LIMIT 100
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let ocr_extracts: Vec<OcrExtractSnapshot> = ocr_rows
            .into_iter()
            .map(|r| OcrExtractSnapshot {
                id: r.get("id"),
                case_id: r.get("case_id"),
                evidence_file_id: r.get("evidence_file_id"),
                file_name: r.get("file_name"),
                sha256_hash: r.get("sha256_hash"),
                page_number: r.get("page_number"),
                extracted_text: r.get("extracted_text"),
                confidence_score: r.get("confidence_score"),
                label: r.get("label"),
            })
            .collect();

        // Load FR-2.4 cross-case matches scoped strictly to same IO's cases
        let cross_rows = sqlx::query(
            r#"
            SELECT a.indicator_type, a.normalized_value,
                   a.case_id AS source_case_id, ca.crime_number AS source_crime_number,
                   a.evidence_file_id AS source_file_id, ea.file_name AS source_file_name,
                   ea.sha256_hash AS source_sha256, ea.confirmed_record_type AS source_rec_type,
                   a.record_table AS source_table, a.record_id AS source_record_id,
                   a.source_location AS source_location,
                   b.case_id AS matched_case_id, cb.crime_number AS matched_crime_number,
                   b.evidence_file_id AS matched_file_id, eb.file_name AS matched_file_name,
                   eb.sha256_hash AS matched_sha256, eb.confirmed_record_type AS matched_rec_type,
                   b.record_table AS matched_table, b.record_id AS matched_record_id,
                   b.source_location AS matched_location
            FROM case_indicators a
            JOIN case_indicators b
              ON a.owner_user_id = b.owner_user_id
             AND a.indicator_type = b.indicator_type
             AND a.normalized_value = b.normalized_value
             AND a.case_id <> b.case_id
            JOIN cases ca ON ca.id = a.case_id
            JOIN cases cb ON cb.id = b.case_id
            JOIN evidence_files ea ON ea.id = a.evidence_file_id
            JOIN evidence_files eb ON eb.id = b.evidence_file_id
            WHERE a.case_id = $1 AND a.owner_user_id = $2
            LIMIT 50
            "#,
        )
        .bind(case_id)
        .bind(owner_user_id)
        .fetch_all(pool)
        .await?;

        let cross_case_matches: Vec<CrossCaseMatch> = cross_rows
            .into_iter()
            .map(|r| {
                let indicator_type: String = r.get("indicator_type");
                let normalized_value: String = r.get("normalized_value");
                let source_case_id: Uuid = r.get("source_case_id");
                let source_crime_number: String = r.get("source_crime_number");
                let matched_case_id: Uuid = r.get("matched_case_id");
                let matched_crime_number: String = r.get("matched_crime_number");
                CrossCaseMatch {
                    indicator_type: indicator_type.clone(),
                    normalized_value: normalized_value.clone(),
                    source_case_id,
                    source_crime_number: source_crime_number.clone(),
                    source_citation: SourceCitation {
                        citation_id: format!(
                            "xsrc:{}:{}",
                            source_case_id,
                            r.get::<i64, _>("source_record_id")
                        ),
                        case_id: source_case_id,
                        crime_number: source_crime_number,
                        evidence_file_id: r.get("source_file_id"),
                        file_name: r.get("source_file_name"),
                        sha256_hash: r.get("source_sha256"),
                        record_type: EvidenceRecordType::from_db_str(r.get("source_rec_type")),
                        record_table: r.get("source_table"),
                        record_id: r.get("source_record_id"),
                        location: r.get("source_location"),
                        snippet: format!("{indicator_type}: {normalized_value}"),
                        is_cross_case: false,
                        is_ocr_extract: None,
                        ocr_confidence: None,
                    },
                    matched_case_id,
                    matched_crime_number: matched_crime_number.clone(),
                    matched_citation: SourceCitation {
                        citation_id: format!(
                            "xmch:{}:{}",
                            matched_case_id,
                            r.get::<i64, _>("matched_record_id")
                        ),
                        case_id: matched_case_id,
                        crime_number: matched_crime_number,
                        evidence_file_id: r.get("matched_file_id"),
                        file_name: r.get("matched_file_name"),
                        sha256_hash: r.get("matched_sha256"),
                        record_type: EvidenceRecordType::from_db_str(r.get("matched_rec_type")),
                        record_table: r.get("matched_table"),
                        record_id: r.get("matched_record_id"),
                        location: r.get("matched_location"),
                        snippet: format!("{indicator_type}: {normalized_value}"),
                        is_cross_case: true,
                        is_ocr_extract: None,
                        ocr_confidence: None,
                    },
                }
            })
            .collect();

        // Derive lightweight deterministic pattern indicators directly from loaded records
        let mut pattern_indicators = Vec::new();
        let night_cdrs: Vec<&CdrRecord> = cdr_records
            .iter()
            .filter(|r| {
                let ist = r.call_timestamp + chrono::Duration::minutes(330);
                let h = ist.hour();
                h >= 22 || h < 5
            })
            .collect();
        if !night_cdrs.is_empty() {
            let sample = night_cdrs[0];
            pattern_indicators.push(PatternIndicator {
                id: format!("night-activity-{case_id}"),
                category: "NIGHT_ACTIVITY".into(),
                severity: if night_cdrs.len() >= 3 { "MEDIUM" } else { "INFO" }.into(),
                title: format!("Night-Time Call Activity ({} calls between 22:00–05:00 IST)", night_cdrs.len()),
                title_ta: format!("இரவு நேர அழைப்புச் செயல்பாடு (22:00–05:00 IST இல் {} அழைப்புகள்)", night_cdrs.len()),
                description: format!(
                    "Detected {} CDR call(s) during late-night IST hours (e.g., {} -> {}).",
                    night_cdrs.len(),
                    sample.calling_number,
                    sample.called_number
                ),
                description_ta: format!(
                    "இரவு நேரத்தில் {} அழைப்புப் பதிவுகள் கண்டறியப்பட்டுள்ளன (எ.கா: {} -> {}).",
                    night_cdrs.len(),
                    sample.calling_number,
                    sample.called_number
                ),
                disclaimer: "Indicator for IO verification only, not a conclusion of guilt (FR-8.6).".into(),
                citations: vec![SourceCitation {
                    citation_id: format!("cdr:{}:{}", sample.evidence_file_id, sample.id),
                    case_id: sample.case_id,
                    crime_number: crime_number.clone(),
                    evidence_file_id: sample.evidence_file_id,
                    file_name: sample.file_name.clone(),
                    sha256_hash: file_hashes
                        .get(&sample.evidence_file_id)
                        .cloned()
                        .unwrap_or_else(|| "0".repeat(64)),
                    record_type: EvidenceRecordType::Cdr,
                    record_table: "cdr_records".into(),
                    record_id: sample.id,
                    location: format!("Row {}", sample.source_row_number),
                    snippet: format!("{} -> {}", sample.calling_number, sample.called_number),
                    is_cross_case: false,
                    is_ocr_extract: None,
                    ocr_confidence: None,
                }],
            });
        }

        let cf_cdrs: Vec<&CdrRecord> = cdr_records.iter().filter(|r| r.call_type == "CF").collect();
        if !cf_cdrs.is_empty() {
            let sample = cf_cdrs[0];
            pattern_indicators.push(PatternIndicator {
                id: format!("call-forwarding-{case_id}"),
                category: "CALL_FORWARDING".into(),
                severity: "HIGH".into(),
                title: format!("Call Forwarding Indicator ({} CF entries)", cf_cdrs.len()),
                title_ta: format!("அழைப்புத் திருப்பிவிடல் குறியீடு ({} CF பதிவுகள்)", cf_cdrs.len()),
                description: format!(
                    "Detected {} call forwarding record(s) involving {} -> {}.",
                    cf_cdrs.len(),
                    sample.calling_number,
                    sample.called_number
                ),
                description_ta: format!(
                    "{} -> {} தொடர்பான {} அழைப்புத் திருப்பிவிடல் பதிவுகள் கண்டறியப்பட்டுள்ளன.",
                    sample.calling_number,
                    sample.called_number,
                    cf_cdrs.len()
                ),
                disclaimer: "Indicator for IO verification only, not a conclusion of guilt (FR-8.6).".into(),
                citations: vec![SourceCitation {
                    citation_id: format!("cdr:{}:{}", sample.evidence_file_id, sample.id),
                    case_id: sample.case_id,
                    crime_number,
                    evidence_file_id: sample.evidence_file_id,
                    file_name: sample.file_name.clone(),
                    sha256_hash: file_hashes
                        .get(&sample.evidence_file_id)
                        .cloned()
                        .unwrap_or_else(|| "0".repeat(64)),
                    record_type: EvidenceRecordType::Cdr,
                    record_table: "cdr_records".into(),
                    record_id: sample.id,
                    location: format!("Row {}", sample.source_row_number),
                    snippet: format!("CF {} -> {}", sample.calling_number, sample.called_number),
                    is_cross_case: false,
                    is_ocr_extract: None,
                    ocr_confidence: None,
                }],
            });
        }

        Ok(CaseEvidenceContext {
            case_meta,
            evidence_files,
            file_hashes,
            cdr_records,
            ipdr_records,
            caf_records,
            bank_transactions,
            ocr_extracts,
            cross_case_matches,
            pattern_indicators,
        })
    }

    /// Retrieves full case-isolated chat history strictly `WHERE case_id = $1` (FR-11.1, FR-11.3).
    pub async fn get_history(pool: &PgPool, case_id: Uuid) -> AppResult<Vec<ChatMessageItem>> {
        let rows = sqlx::query(
            r#"
            SELECT id, case_id, role, language, content, citations_json, tool_calls_json,
                   is_legal_advisory, is_ocr_sourced, ocr_confidence,
                   model_name, model_version, created_at
            FROM chat_messages
            WHERE case_id = $1
            ORDER BY created_at ASC, id ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let role: String = row.get("role");
            let citations: Vec<SourceCitation> =
                serde_json::from_value(row.get::<Value, _>("citations_json")).unwrap_or_default();
            let tool_calls: Vec<LlmToolCallRecord> =
                serde_json::from_value(row.get::<Value, _>("tool_calls_json")).unwrap_or_default();
            let has_doc_tool = tool_calls
                .iter()
                .any(|t| t.tool_name == "prepare_document_request");
            let is_refusal = role == "ASSISTANT" && citations.is_empty() && !has_doc_tool;

            items.push(ChatMessageItem {
                id: row.get("id"),
                case_id: row.get("case_id"),
                role,
                language: row.get("language"),
                content: row.get("content"),
                citations,
                tool_calls,
                is_legal_advisory: row.get("is_legal_advisory"),
                is_refusal,
                is_ocr_sourced: row.get("is_ocr_sourced"),
                ocr_confidence: row.get("ocr_confidence"),
                model_name: row.get("model_name"),
                model_version: row.get("model_version"),
                created_at: row.get("created_at"),
            });
        }

        Ok(items)
    }

    /// Retrieves stored conversation summaries strictly `WHERE case_id = $1` (FR-11.2, FR-11.3).
    pub async fn get_summaries(pool: &PgPool, case_id: Uuid) -> AppResult<Vec<ChatSummaryRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT id, case_id, covered_up_to_message_id, summary_text, token_estimate, created_at
            FROM chat_summaries
            WHERE case_id = $1
            ORDER BY created_at ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| ChatSummaryRecord {
                id: r.get("id"),
                case_id: r.get("case_id"),
                covered_up_to_message_id: r.get("covered_up_to_message_id"),
                summary_text: r.get("summary_text"),
                token_estimate: r.get("token_estimate"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Automatically creates a `chat_summaries` record when unsummarized message history
    /// for `case_id` exceeds `max_token_budget` (FR-11.2).
    pub async fn maybe_summarize_history(
        pool: &PgPool,
        case_id: Uuid,
        max_token_budget: usize,
        keep_recent: usize,
    ) -> AppResult<Option<ChatSummaryRecord>> {
        let history = Self::get_history(pool, case_id).await?;
        let existing_summaries = Self::get_summaries(pool, case_id).await?;

        // Find index after the last summarized message
        let start_idx = existing_summaries
            .last()
            .and_then(|s| {
                history
                    .iter()
                    .position(|m| m.id == s.covered_up_to_message_id)
                    .map(|idx| idx + 1)
            })
            .unwrap_or(0);

        let unsummarized = &history[start_idx..];
        let total_tokens: usize = unsummarized
            .iter()
            .map(|m| estimate_tokens(&m.content))
            .sum();

        if total_tokens <= max_token_budget || unsummarized.len() <= keep_recent {
            return Ok(None);
        }

        let summarize_count = unsummarized.len().saturating_sub(keep_recent);
        if summarize_count == 0 {
            return Ok(None);
        }

        let to_summarize = &unsummarized[..summarize_count];
        let last_covered = &to_summarize[to_summarize.len() - 1];

        let mut summary_lines = vec![format!(
            "Case {case_id} conversation digest ({} archived messages):",
            to_summarize.len()
        )];
        for msg in to_summarize {
            let excerpt: String = msg
                .content
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(140)
                .collect();
            let cites: Vec<String> = msg
                .citations
                .iter()
                .take(3)
                .map(|c| format!("[{}, {}]", c.file_name, c.location))
                .collect();
            if cites.is_empty() {
                summary_lines.push(format!("- {}: {}", msg.role, excerpt));
            } else {
                summary_lines.push(format!(
                    "- {}: {} (refs: {})",
                    msg.role,
                    excerpt,
                    cites.join(", ")
                ));
            }
        }
        let summary_text = summary_lines.join("\n");
        let token_estimate = estimate_tokens(&summary_text) as i32;

        let id = Uuid::new_v4();
        let created_at = Utc::now();
        sqlx::query(
            r#"
            INSERT INTO chat_summaries (
                id, case_id, covered_up_to_message_id, summary_text, token_estimate, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6)
            "#,
        )
        .bind(id)
        .bind(case_id)
        .bind(last_covered.id)
        .bind(&summary_text)
        .bind(token_estimate)
        .bind(created_at)
        .execute(pool)
        .await?;

        Ok(Some(ChatSummaryRecord {
            id,
            case_id,
            covered_up_to_message_id: last_covered.id,
            summary_text,
            token_estimate,
            created_at,
        }))
    }

    /// Sends a user message, executes the configured `LlmService`, enforces guardrails,
    /// persists strictly under `case_id`, triggers auto-summarization if needed,
    /// and logs `CHAT_QUERY` with `model_version` to `audit_logs` (FR-15.9).
    pub async fn send_message(
        pool: &PgPool,
        llm: &dyn LlmService,
        actor: &ChatActor,
        req: SendChatRequest,
    ) -> AppResult<ChatMessageItem> {
        Self::send_message_with_options(
            pool,
            llm,
            actor,
            req,
            DEFAULT_CHAT_TOKEN_BUDGET,
            DEFAULT_KEEP_RECENT_TURNS,
            None,
        )
        .await
    }

    /// Streaming + configurable token-budget variant of `send_message`.
    pub async fn send_message_with_options(
        pool: &PgPool,
        llm: &dyn LlmService,
        actor: &ChatActor,
        req: SendChatRequest,
        max_token_budget: usize,
        keep_recent_turns: usize,
        on_chunk: Option<Box<dyn Fn(String) + Send + Sync>>,
    ) -> AppResult<ChatMessageItem> {
        if actor.role != UserRole::Io {
            return Err(AppError::forbidden_role("chat:send"));
        }
        let message_text = req.message.trim();
        if message_text.is_empty() {
            return Err(AppError::validation(
                "message",
                "Chat message cannot be empty.",
            ));
        }

        // Load case-scoped evidence context (verifies case exists)
        let evidence_context = Self::load_case_evidence_context(pool, req.case_id).await?;

        // Detect officer's language (FR-7.2)
        let detected_language = detect_language(message_text, req.preferred_language.as_deref());
        let preferred_lang = req
            .preferred_language
            .as_deref()
            .and_then(SupportedLanguage::from_code);

        // Load prior history & summaries strictly for THIS case BEFORE inserting new message
        let prior_messages = Self::get_history(pool, req.case_id).await?;
        let prior_summaries = Self::get_summaries(pool, req.case_id).await?;

        // Persist user message strictly under req.case_id
        let user_msg_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO chat_messages (
                id, case_id, user_id, role, language, content,
                citations_json, tool_calls_json, is_legal_advisory, is_ocr_sourced
            )
            VALUES ($1, $2, $3, 'USER', $4, $5, '[]'::jsonb, '[]'::jsonb, FALSE, FALSE)
            "#,
        )
        .bind(user_msg_id)
        .bind(req.case_id)
        .bind(actor.user_id)
        .bind(detected_language.as_str())
        .bind(message_text)
        .execute(pool)
        .await?;

        // Build case-isolated conversation window (excluding archived messages if summarized)
        let window_start = prior_summaries
            .last()
            .and_then(|s| {
                prior_messages
                    .iter()
                    .position(|m| m.id == s.covered_up_to_message_id)
                    .map(|idx| idx + 1)
            })
            .unwrap_or(0);

        let history_turns: Vec<ConversationTurn> = prior_messages[window_start..]
            .iter()
            .map(|m| ConversationTurn {
                role: m.role.clone(),
                language: SupportedLanguage::from_code(&m.language)
                    .unwrap_or(SupportedLanguage::En),
                content: m.content.clone(),
                citations: m.citations.clone(),
                created_at: m.created_at,
            })
            .collect();

        let summary_texts: Vec<String> = prior_summaries
            .iter()
            .map(|s| s.summary_text.clone())
            .collect();

        let provider_info = llm.provider_info();
        let legal_requested = is_legal_advice_requested(message_text);
        let system_prompt = build_system_prompt(
            &evidence_context.case_meta,
            detected_language,
            legal_requested,
            provider_info.supports_tools,
        );

        let llm_request = LlmRequest {
            case_id: req.case_id,
            user_message: message_text.to_string(),
            preferred_language: preferred_lang,
            detected_language,
            system_prompt,
            history: history_turns,
            summaries: summary_texts,
            evidence_context: evidence_context.clone(),
            available_tools: LlmToolCatalog::all_tools(),
        };

        let raw_response = match on_chunk {
            Some(cb) => llm.generate_stream(llm_request, cb).await?,
            None => llm.generate(llm_request).await?,
        };

        // Second-line deterministic guardrail verification
        let response =
            validate_and_enforce_guardrails(message_text, raw_response, &evidence_context);

        let assistant_msg_id = Uuid::new_v4();
        let created_at = Utc::now();
        let citations_json = serde_json::to_value(&response.citations).unwrap_or(json!([]));
        let tool_calls_json = serde_json::to_value(&response.tool_calls).unwrap_or(json!([]));

        sqlx::query(
            r#"
            INSERT INTO chat_messages (
                id, case_id, user_id, role, language, content,
                citations_json, tool_calls_json, is_legal_advisory,
                is_ocr_sourced, ocr_confidence, model_name, model_version, created_at
            )
            VALUES ($1, $2, $3, 'ASSISTANT', $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
            "#,
        )
        .bind(assistant_msg_id)
        .bind(req.case_id)
        .bind(actor.user_id)
        .bind(response.language.as_str())
        .bind(&response.content)
        .bind(&citations_json)
        .bind(&tool_calls_json)
        .bind(response.is_legal_advisory)
        .bind(response.is_ocr_sourced)
        .bind(response.ocr_confidence)
        .bind(&response.model_name)
        .bind(&response.model_version)
        .bind(created_at)
        .execute(pool)
        .await?;

        // Update case activity timestamp
        sqlx::query("UPDATE cases SET last_activity_at = NOW(), updated_at = NOW() WHERE id = $1")
            .bind(req.case_id)
            .execute(pool)
            .await?;

        // Trigger auto-summarization if history now exceeds context token budget (FR-11.2)
        let _ =
            Self::maybe_summarize_history(pool, req.case_id, max_token_budget, keep_recent_turns)
                .await?;

        // Log CHAT_QUERY audit event with model_version (FR-15.9) without raw sensitive query text
        let tool_names: Vec<&str> = response
            .tool_calls
            .iter()
            .map(|t| t.tool_name.as_str())
            .collect();
        let model_tag = format!("{}:{}", response.model_name, response.model_version);
        append_audit_event(
            pool,
            "CHAT_QUERY",
            Some(actor.user_id),
            &actor.username,
            Some(actor.role),
            Some(req.case_id),
            None,
            Some(&model_tag),
            json!({
                "language": response.language.as_str(),
                "citationCount": response.citations.len(),
                "toolNames": tool_names,
                "isLegalAdvisory": response.is_legal_advisory,
                "isRefusal": response.is_refusal,
                "isOcrSourced": response.is_ocr_sourced
            }),
        )
        .await?;

        Ok(ChatMessageItem {
            id: assistant_msg_id,
            case_id: req.case_id,
            role: "ASSISTANT".to_string(),
            language: response.language.as_str().to_string(),
            content: response.content,
            citations: response.citations,
            tool_calls: response.tool_calls,
            is_legal_advisory: response.is_legal_advisory,
            is_refusal: response.is_refusal,
            is_ocr_sourced: response.is_ocr_sourced,
            ocr_confidence: response.ocr_confidence,
            model_name: Some(response.model_name),
            model_version: Some(response.model_version),
            created_at,
        })
    }

    /// Lists all registered local AI model releases from `model_releases` (FR-15.2).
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

        Ok(rows
            .into_iter()
            .map(|r| {
                let cfg: Value = r.get("config_json");
                ModelReleaseInfo {
                    id: r.get("id"),
                    model_name: r.get("model_name"),
                    version: r.get("version"),
                    provider: r.get("provider"),
                    license: r.get("license"),
                    sha256_hash: r.get("sha256_hash"),
                    is_active: r.get("is_active"),
                    endpoint_url: cfg
                        .get("endpointUrl")
                        .and_then(|v| v.as_str())
                        .unwrap_or("http://127.0.0.1:11434")
                        .to_string(),
                    num_ctx: cfg.get("numCtx").and_then(|v| v.as_i64()).unwrap_or(4096) as i32,
                    supports_tools: cfg
                        .get("supportsTools")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                    supports_think_disable: cfg
                        .get("supportsThinkDisable")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    installed_at: r.get("installed_at"),
                }
            })
            .collect())
    }
}
