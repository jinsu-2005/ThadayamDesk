//! Strictly read-only evidence folder scanner, SHA-256 pre-hasher, PDF text-layer
//! vs scanned-PDF detector, record-type classifier, and integrity verifier
//! (FR-3.1 .. FR-3.5, FR-4.1, FR-4.2, FR-12.6).

use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};

use calamine::{open_workbook_auto, Data, Reader};
use chrono::Utc;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::audit::{event_types, AuditEventInput, AuditService};
use crate::contracts::{
    EvidenceFileFormat, EvidenceFileItem, EvidenceFileStatus, EvidenceRecordType, FolderScanResult,
    IntegrityVerificationItem,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::evidence::case_service::{fetch_owned_case_or_deny, require_io_owner_actor};
use crate::integrity::{
    compute_file_sha256_readonly, display_clean_path, ensure_path_within_folder,
    is_inside_excluded_output_dir,
};

const TEXT_PEEK_LIMIT_BYTES: usize = 16 * 1024;
const PDF_TEXT_LAYER_MIN_ALNUM: usize = 10;

struct FileInspection {
    file_format: EvidenceFileFormat,
    detected_record_type: EvidenceRecordType,
    status: EvidenceFileStatus,
    skip_reason: Option<String>,
}

pub struct EvidenceScanner;

impl EvidenceScanner {
    /// Performs a strictly read-only walk of the case's assigned `evidence_folder_path`:
    /// - ALWAYS skips `output_folder_path` (FR-12.6).
    /// - Computes raw-byte SHA-256 BEFORE any header/content inspection (FR-4.1).
    /// - Detects file format (including native text-layer PDF vs scanned PDF via `lopdf`).
    /// - Heuristically classifies record type (`CDR`, `IPDR`, `CAF`, `BANK_STATEMENT`, `OTHER`).
    /// - Skips unreadable/unsupported files with explicit `skip_reason` without aborting (FR-3.5).
    /// - Upserts `evidence_files` with `READY`/`NEEDS_OCR`/`UNSUPPORTED` — NEVER auto-parses (FR-3.3).
    /// - Logs `FILE_SCAN` to `audit_logs`.
    pub async fn scan_case_folder(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
    ) -> AppResult<FolderScanResult> {
        let actor = require_io_owner_actor(pool, owner_user_id, "evidence:scan").await?;
        let case = fetch_owned_case_or_deny(pool, &actor, case_id, "evidence:scan").await?;

        let evidence_folder_str = case.evidence_folder_path.ok_or_else(|| {
            AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                "No evidence folder has been assigned to this case.",
            )
        })?;

        let evidence_root = PathBuf::from(&evidence_folder_str);
        if !evidence_root.exists() || !evidence_root.is_dir() {
            return Err(AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                format!(
                    "Assigned evidence folder is unavailable: {}",
                    display_clean_path(&evidence_root)
                ),
            ));
        }

        let canonical_root = std::fs::canonicalize(&evidence_root).unwrap_or(evidence_root.clone());
        let output_dir = PathBuf::from(&case.output_folder_path);

        let mut excluded_output_folder_skipped = false;
        let mut discovered_files: Vec<(String, PathBuf)> = Vec::new();
        let mut unreadable_entries: Vec<String> = Vec::new();

        let mut walk_iter = WalkDir::new(&canonical_root)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter();

        while let Some(entry_res) = walk_iter.next() {
            let entry = match entry_res {
                Ok(e) => e,
                Err(err) => {
                    unreadable_entries.push(err.to_string());
                    continue;
                }
            };

            let entry_path = entry.path();

            // Always exclude case output folder and everything beneath it (FR-12.6).
            if is_inside_excluded_output_dir(entry_path, &output_dir) {
                excluded_output_folder_skipped = true;
                if entry.file_type().is_dir() {
                    walk_iter.skip_current_dir();
                }
                continue;
            }

            if entry.file_type().is_dir() {
                continue;
            }

            // Skip symlinks or anything resolving outside the assigned folder boundary.
            if entry.file_type().is_symlink() {
                continue;
            }
            let Ok(verified_path) = ensure_path_within_folder(entry_path, &canonical_root) else {
                continue;
            };

            if is_inside_excluded_output_dir(&verified_path, &output_dir) {
                excluded_output_folder_skipped = true;
                continue;
            }

            let rel_path = verified_path
                .strip_prefix(&canonical_root)
                .unwrap_or(&verified_path);
            let rel_str = rel_path.to_string_lossy().replace('\\', "/");

            discovered_files.push((rel_str, verified_path));
        }

        discovered_files.sort_by(|a, b| a.0.cmp(&b.0));

        let mut scanned_items = Vec::with_capacity(discovered_files.len());
        let mut ready_count = 0usize;
        let mut needs_ocr_count = 0usize;
        let mut unsupported_count = 0usize;

        for (relative_path, abs_path) in discovered_files {
            // FR-4.1: Hash raw bytes strictly read-only BEFORE any header or content inspection.
            let (sha256_hash, file_size_u64) = match compute_file_sha256_readonly(&abs_path) {
                Ok(res) => res,
                Err(err) => {
                    unreadable_entries.push(format!("{relative_path}: {}", err.message));
                    continue;
                }
            };
            let file_size_bytes = i64::try_from(file_size_u64).unwrap_or(i64::MAX);

            let file_name = abs_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| relative_path.clone());
            let clean_abs_path = display_clean_path(&abs_path);

            // Perform read-only format + header inspection without modifying source bytes.
            let inspection = inspect_file_readonly(&abs_path, &file_name);

            let upserted = upsert_evidence_file(
                pool,
                case_id,
                &file_name,
                &relative_path,
                &clean_abs_path,
                file_size_bytes,
                &sha256_hash,
                &inspection,
            )
            .await?;

            match upserted.status {
                EvidenceFileStatus::Ready
                | EvidenceFileStatus::Parsing
                | EvidenceFileStatus::Parsed
                | EvidenceFileStatus::OcrDone => {
                    if upserted.status == EvidenceFileStatus::Ready {
                        ready_count += 1;
                    }
                }
                EvidenceFileStatus::NeedsOcr => needs_ocr_count += 1,
                EvidenceFileStatus::Unsupported | EvidenceFileStatus::Error => {
                    unsupported_count += 1;
                }
            }

            scanned_items.push(upserted);
        }

        let scanned_at = Utc::now();

        sqlx::query("UPDATE cases SET last_activity_at = $1 WHERE id = $2")
            .bind(scanned_at)
            .bind(case_id)
            .execute(pool)
            .await?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::FILE_SCAN, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_source_file_ref(&evidence_folder_str)
                .with_details(serde_json::json!({
                    "totalFiles": scanned_items.len(),
                    "readyCount": ready_count,
                    "needsOcrCount": needs_ocr_count,
                    "unsupportedCount": unsupported_count,
                    "excludedOutputFolderSkipped": excluded_output_folder_skipped,
                    "unreadableSkippedCount": unreadable_entries.len()
                })),
        )
        .await?;

        Ok(FolderScanResult {
            case_id,
            folder_path: evidence_folder_str,
            scanned_at,
            total_files: scanned_items.len(),
            ready_count,
            needs_ocr_count,
            unsupported_count,
            excluded_output_folder_skipped,
            files: scanned_items,
        })
    }

    /// Lists all catalogued evidence files for a case after verifying officer ownership.
    pub async fn list_evidence_files(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
    ) -> AppResult<Vec<EvidenceFileItem>> {
        let actor = require_io_owner_actor(pool, owner_user_id, "case:open").await?;
        let _case = fetch_owned_case_or_deny(pool, &actor, case_id, "case:open").await?;

        let rows = sqlx::query(
            r#"
            SELECT id, case_id, file_name, relative_path, absolute_path, file_size_bytes,
                   sha256_hash, file_format, detected_record_type, confirmed_record_type,
                   status, skip_reason, rows_read, rows_imported, rows_rejected,
                   warnings_json, first_read_at, last_parsed_at
            FROM evidence_files
            WHERE case_id = $1
            ORDER BY relative_path ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(map_evidence_row(&row)?);
        }
        Ok(items)
    }

    /// Allows the owning IO to confirm or reclassify an evidence file's record type (FR-3.4).
    pub async fn reclassify_evidence_file(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
        evidence_file_id: Uuid,
        record_type: EvidenceRecordType,
    ) -> AppResult<EvidenceFileItem> {
        let actor = require_io_owner_actor(pool, owner_user_id, "evidence:reclassify").await?;
        let _case = fetch_owned_case_or_deny(pool, &actor, case_id, "evidence:reclassify").await?;

        let row = sqlx::query(
            r#"
            UPDATE evidence_files
            SET confirmed_record_type = $1
            WHERE id = $2 AND case_id = $3
            RETURNING id, case_id, file_name, relative_path, absolute_path, file_size_bytes,
                      sha256_hash, file_format, detected_record_type, confirmed_record_type,
                      status, skip_reason, rows_read, rows_imported, rows_rejected,
                      warnings_json, first_read_at, last_parsed_at
            "#,
        )
        .bind(record_type.as_db_str())
        .bind(evidence_file_id)
        .bind(case_id)
        .fetch_optional(pool)
        .await?;

        let Some(row) = row else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                "Evidence file not found in this case.",
            ));
        };

        let item = map_evidence_row(&row)?;

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::CASE_ACCESS, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_source_file_ref(&item.file_name)
                .with_details(serde_json::json!({
                    "operation": "reclassify_evidence_file",
                    "evidenceFileId": item.id,
                    "detectedRecordType": item.detected_record_type.as_db_str(),
                    "confirmedRecordType": item.confirmed_record_type.as_db_str()
                })),
        )
        .await?;

        Ok(item)
    }

    /// Re-hashes every catalogued original evidence file strictly read-only and compares
    /// against the stored SHA-256 recorded on first read (FR-4.1, FR-4.2).
    pub async fn verify_case_integrity(
        pool: &PgPool,
        owner_user_id: Uuid,
        case_id: Uuid,
    ) -> AppResult<Vec<IntegrityVerificationItem>> {
        let actor = require_io_owner_actor(pool, owner_user_id, "evidence:scan").await?;
        let _case = fetch_owned_case_or_deny(pool, &actor, case_id, "evidence:scan").await?;

        let files = Self::list_evidence_files(pool, owner_user_id, case_id).await?;
        let mut results = Vec::with_capacity(files.len());
        let mut verified_count = 0usize;
        let mut mismatch_count = 0usize;

        for file in files {
            let item = match compute_file_sha256_readonly(Path::new(&file.absolute_path)) {
                Ok((actual_hash, _)) => {
                    if actual_hash.eq_ignore_ascii_case(&file.sha256_hash) {
                        verified_count += 1;
                        IntegrityVerificationItem {
                            evidence_file_id: file.id,
                            file_name: file.file_name,
                            expected_sha256: file.sha256_hash,
                            actual_sha256: Some(actual_hash),
                            verified: true,
                            message: "SHA-256 verified intact; original evidence file unaltered."
                                .to_string(),
                        }
                    } else {
                        mismatch_count += 1;
                        IntegrityVerificationItem {
                            evidence_file_id: file.id,
                            file_name: file.file_name,
                            expected_sha256: file.sha256_hash.clone(),
                            actual_sha256: Some(actual_hash.clone()),
                            verified: false,
                            message: format!(
                                "SHA-256 mismatch detected! Expected {}, found {}.",
                                file.sha256_hash, actual_hash
                            ),
                        }
                    }
                }
                Err(err) => {
                    mismatch_count += 1;
                    IntegrityVerificationItem {
                        evidence_file_id: file.id,
                        file_name: file.file_name,
                        expected_sha256: file.sha256_hash,
                        actual_sha256: None,
                        verified: false,
                        message: format!(
                            "Original evidence file could not be verified: {}",
                            err.message
                        ),
                    }
                }
            };
            results.push(item);
        }

        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::FILE_SCAN, &actor.username)
                .with_user(actor.id, actor.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "operation": "verify_case_integrity",
                    "totalChecked": results.len(),
                    "verifiedCount": verified_count,
                    "mismatchCount": mismatch_count
                })),
        )
        .await?;

        Ok(results)
    }
}

#[allow(clippy::too_many_arguments)]
async fn upsert_evidence_file(
    pool: &PgPool,
    case_id: Uuid,
    file_name: &str,
    relative_path: &str,
    absolute_path: &str,
    file_size_bytes: i64,
    sha256_hash: &str,
    inspection: &FileInspection,
) -> AppResult<EvidenceFileItem> {
    let row = sqlx::query(
        r#"
        INSERT INTO evidence_files (
            case_id, file_name, relative_path, absolute_path, file_size_bytes,
            sha256_hash, file_format, detected_record_type, confirmed_record_type,
            status, skip_reason
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8, $9, $10)
        ON CONFLICT (case_id, relative_path) DO UPDATE SET
            file_name = EXCLUDED.file_name,
            absolute_path = EXCLUDED.absolute_path,
            file_size_bytes = EXCLUDED.file_size_bytes,
            file_format = EXCLUDED.file_format,
            detected_record_type = EXCLUDED.detected_record_type,
            skip_reason = CASE
                WHEN evidence_files.sha256_hash = EXCLUDED.sha256_hash
                     AND evidence_files.status IN ('PARSED', 'OCR_DONE')
                THEN evidence_files.skip_reason
                ELSE EXCLUDED.skip_reason
            END,
            status = CASE
                WHEN evidence_files.sha256_hash = EXCLUDED.sha256_hash
                     AND evidence_files.status IN ('PARSED', 'OCR_DONE', 'PARSING')
                THEN evidence_files.status
                ELSE EXCLUDED.status
            END,
            warnings_json = CASE
                WHEN evidence_files.sha256_hash <> EXCLUDED.sha256_hash
                THEN evidence_files.warnings_json || '["File SHA-256 changed since previous scan."]'::jsonb
                ELSE evidence_files.warnings_json
            END,
            sha256_hash = EXCLUDED.sha256_hash
        RETURNING id, case_id, file_name, relative_path, absolute_path, file_size_bytes,
                  sha256_hash, file_format, detected_record_type, confirmed_record_type,
                  status, skip_reason, rows_read, rows_imported, rows_rejected,
                  warnings_json, first_read_at, last_parsed_at
        "#,
    )
    .bind(case_id)
    .bind(file_name)
    .bind(relative_path)
    .bind(absolute_path)
    .bind(file_size_bytes)
    .bind(sha256_hash)
    .bind(inspection.file_format.as_db_str())
    .bind(inspection.detected_record_type.as_db_str())
    .bind(inspection.status.as_db_str())
    .bind(&inspection.skip_reason)
    .fetch_one(pool)
    .await?;

    map_evidence_row(&row)
}

fn inspect_file_readonly(path: &Path, file_name: &str) -> FileInspection {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "csv" | "tsv" => {
            let sample = peek_text_sample_readonly(path).unwrap_or_default();
            let record_type = detect_record_type(file_name, &sample);
            FileInspection {
                file_format: EvidenceFileFormat::Csv,
                detected_record_type: record_type,
                status: EvidenceFileStatus::Ready,
                skip_reason: None,
            }
        }
        "xlsx" | "xlsm" => inspect_spreadsheet_readonly(path, file_name, EvidenceFileFormat::Xlsx),
        "xls" => inspect_spreadsheet_readonly(path, file_name, EvidenceFileFormat::Xls),
        "pdf" => inspect_pdf_readonly(path, file_name),
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" => {
            let record_type = detect_record_type(file_name, "");
            FileInspection {
                file_format: EvidenceFileFormat::Image,
                detected_record_type: record_type,
                status: EvidenceFileStatus::NeedsOcr,
                skip_reason: Some(
                    "Image file requires OCR extraction before parsing (FR-6.1).".to_string(),
                ),
            }
        }
        "txt" | "log" => {
            let sample = peek_text_sample_readonly(path).unwrap_or_default();
            let record_type = detect_record_type(file_name, &sample);
            FileInspection {
                file_format: EvidenceFileFormat::Text,
                detected_record_type: record_type,
                status: EvidenceFileStatus::Ready,
                skip_reason: None,
            }
        }
        other => {
            let ext_label = if other.is_empty() {
                "<no extension>".to_string()
            } else {
                format!(".{other}")
            };
            FileInspection {
                file_format: EvidenceFileFormat::Unsupported,
                detected_record_type: EvidenceRecordType::Other,
                status: EvidenceFileStatus::Unsupported,
                skip_reason: Some(format!("Unsupported file format '{ext_label}' (FR-3.5).")),
            }
        }
    }
}

fn peek_text_sample_readonly(path: &Path) -> std::io::Result<String> {
    let mut file = OpenOptions::new().read(true).write(false).open(path)?;
    let mut buf = vec![0u8; TEXT_PEEK_LIMIT_BYTES];
    let n = file.read(&mut buf)?;
    buf.truncate(n);
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn inspect_spreadsheet_readonly(
    path: &Path,
    file_name: &str,
    format: EvidenceFileFormat,
) -> FileInspection {
    match open_workbook_auto(path) {
        Ok(mut workbook) => {
            let mut sample = String::new();
            if let Some(first_sheet) = workbook.sheet_names().first().cloned() {
                if let Ok(range) = workbook.worksheet_range(&first_sheet) {
                    for row in range.rows().take(25) {
                        for cell in row {
                            match cell {
                                Data::Empty => {}
                                other => {
                                    sample.push_str(&other.to_string());
                                    sample.push(' ');
                                }
                            }
                        }
                        sample.push('\n');
                        if sample.len() >= TEXT_PEEK_LIMIT_BYTES {
                            break;
                        }
                    }
                }
            }
            let record_type = detect_record_type(file_name, &sample);
            FileInspection {
                file_format: format,
                detected_record_type: record_type,
                status: EvidenceFileStatus::Ready,
                skip_reason: None,
            }
        }
        Err(err) => FileInspection {
            file_format: EvidenceFileFormat::Unsupported,
            detected_record_type: EvidenceRecordType::Other,
            status: EvidenceFileStatus::Unsupported,
            skip_reason: Some(format!(
                "Unreadable or corrupted spreadsheet file: {err} (FR-3.5)."
            )),
        },
    }
}

fn inspect_pdf_readonly(path: &Path, file_name: &str) -> FileInspection {
    let doc = match lopdf::Document::load(path) {
        Ok(d) => d,
        Err(err) => {
            return FileInspection {
                file_format: EvidenceFileFormat::Unsupported,
                detected_record_type: EvidenceRecordType::Other,
                status: EvidenceFileStatus::Unsupported,
                skip_reason: Some(format!("Unreadable or encrypted PDF file: {err} (FR-3.5).")),
            };
        }
    };

    let page_numbers: Vec<u32> = doc.get_pages().keys().copied().take(5).collect();
    if page_numbers.is_empty() {
        return FileInspection {
            file_format: EvidenceFileFormat::Unsupported,
            detected_record_type: EvidenceRecordType::Other,
            status: EvidenceFileStatus::Unsupported,
            skip_reason: Some("PDF contains zero readable pages (FR-3.5).".to_string()),
        };
    }

    let mut extracted = String::new();
    for page_num in &page_numbers {
        if let Ok(text) = doc.extract_text(&[*page_num]) {
            extracted.push_str(&text);
            extracted.push('\n');
            if extracted.len() >= TEXT_PEEK_LIMIT_BYTES {
                break;
            }
        }
    }

    let alnum_count = extracted.chars().filter(|c| c.is_alphanumeric()).count();

    if alnum_count >= PDF_TEXT_LAYER_MIN_ALNUM {
        let record_type = detect_record_type(file_name, &extracted);
        FileInspection {
            file_format: EvidenceFileFormat::PdfNative,
            detected_record_type: record_type,
            status: EvidenceFileStatus::Ready,
            skip_reason: None,
        }
    } else {
        let record_type = detect_record_type(file_name, "");
        FileInspection {
            file_format: EvidenceFileFormat::PdfScanned,
            detected_record_type: record_type,
            status: EvidenceFileStatus::NeedsOcr,
            skip_reason: Some(
                "Scanned PDF has no extractable text layer; requires OCR before parsing (FR-6.1)."
                    .to_string(),
            ),
        }
    }
}

/// Heuristically classifies an evidence file's telecom/financial record type
/// (`CDR`, `IPDR`, `CAF`, `BANK_STATEMENT`, `OTHER`) from filename and read-only header sample.
pub fn detect_record_type(file_name: &str, content_sample: &str) -> EvidenceRecordType {
    let fname = file_name.to_ascii_lowercase();
    let text = content_sample.to_ascii_lowercase();

    let mut cdr_score = 0u32;
    let mut ipdr_score = 0u32;
    let mut caf_score = 0u32;
    let mut bank_score = 0u32;

    // Filename signals
    if fname.contains("cdr") || fname.contains("call_detail") || fname.contains("calldetail") {
        cdr_score += 4;
    }
    if fname.contains("ipdr") {
        ipdr_score += 5;
    }
    if fname.contains("caf") || fname.contains("subscriber") || fname.contains("kyc") {
        caf_score += 4;
    }
    if fname.contains("bank")
        || fname.contains("statement")
        || fname.contains("stmt")
        || fname.contains("passbook")
        || fname.contains("sbi")
        || fname.contains("hdfc")
        || fname.contains("icici")
        || fname.contains("axis")
    {
        bank_score += 4;
    }

    // Header / content signals
    let cdr_keywords = [
        "calling_number",
        "called_number",
        "calling no",
        "called no",
        "a_party",
        "b_party",
        "a party",
        "b party",
        "call_type",
        "call type",
        "duration",
        "imei",
        "imsi",
        "cell_id",
        "first_cgi",
        "last_cgi",
        "roaming",
    ];
    for kw in cdr_keywords {
        if text.contains(kw) {
            cdr_score += 2;
        }
    }

    let ipdr_keywords = [
        "source_ip",
        "src_ip",
        "source ip",
        "destination_ip",
        "dest_ip",
        "dst_ip",
        "destination ip",
        "public_ip",
        "translated_ip",
        "cgnat",
        "nat_type",
        "session_start",
        "source_port",
        "destination_port",
        "uplink",
        "downlink",
        "data_volume",
    ];
    for kw in ipdr_keywords {
        if text.contains(kw) {
            ipdr_score += 2;
        }
    }

    let caf_keywords = [
        "subscriber_name",
        "subscriber name",
        "customer_name",
        "customer name",
        "father",
        "spouse",
        "aadhaar",
        "id_type",
        "id_number",
        "sim_iccid",
        "iccid",
        "activation_date",
        "date_of_birth",
        "alternate_number",
        "local_address",
        "permanent_address",
    ];
    for kw in caf_keywords {
        if text.contains(kw) {
            caf_score += 2;
        }
    }

    let bank_keywords = [
        "narration",
        "particulars",
        "debit",
        "credit",
        "withdrawal",
        "deposit",
        "closing_balance",
        "balance",
        "txn_date",
        "value_date",
        "account_number",
        "account no",
        "ifsc",
        "utr",
        "neft",
        "rtgs",
        "imps",
        "upi",
    ];
    for kw in bank_keywords {
        if text.contains(kw) {
            bank_score += 2;
        }
    }

    let candidates = [
        (EvidenceRecordType::Cdr, cdr_score),
        (EvidenceRecordType::Ipdr, ipdr_score),
        (EvidenceRecordType::Caf, caf_score),
        (EvidenceRecordType::BankStatement, bank_score),
    ];

    let mut best = (EvidenceRecordType::Other, 0u32);
    for (rec_type, score) in candidates {
        if score > best.1 {
            best = (rec_type, score);
        }
    }

    if best.1 >= 4 {
        best.0
    } else {
        EvidenceRecordType::Other
    }
}

fn map_evidence_row(row: &sqlx::postgres::PgRow) -> AppResult<EvidenceFileItem> {
    let format_str: String = row.try_get("file_format")?;
    let detected_str: String = row.try_get("detected_record_type")?;
    let confirmed_str: String = row.try_get("confirmed_record_type")?;
    let status_str: String = row.try_get("status")?;
    let warnings_json: serde_json::Value = row.try_get("warnings_json")?;
    let warnings: Vec<String> = serde_json::from_value(warnings_json).unwrap_or_default();

    Ok(EvidenceFileItem {
        id: row.try_get("id")?,
        case_id: row.try_get("case_id")?,
        file_name: row.try_get("file_name")?,
        relative_path: row.try_get("relative_path")?,
        absolute_path: row.try_get("absolute_path")?,
        file_size_bytes: row.try_get("file_size_bytes")?,
        sha256_hash: row.try_get("sha256_hash")?,
        file_format: EvidenceFileFormat::from_db_str(&format_str),
        detected_record_type: EvidenceRecordType::from_db_str(&detected_str),
        confirmed_record_type: EvidenceRecordType::from_db_str(&confirmed_str),
        status: EvidenceFileStatus::from_db_str(&status_str),
        skip_reason: row.try_get("skip_reason")?,
        rows_read: row.try_get("rows_read")?,
        rows_imported: row.try_get("rows_imported")?,
        rows_rejected: row.try_get("rows_rejected")?,
        warnings,
        first_read_at: row.try_get("first_read_at")?,
        last_parsed_at: row.try_get("last_parsed_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_telecom_and_bank_record_types_heuristically() {
        assert_eq!(
            detect_record_type(
                "jio_dump.csv",
                "calling_number,called_number,call_type,duration,imei,cell_id"
            ),
            EvidenceRecordType::Cdr
        );
        assert_eq!(
            detect_record_type(
                "dot_2021.csv",
                "subscriber_number,source_ip,destination_ip,public_ip,cgnat,session_start"
            ),
            EvidenceRecordType::Ipdr
        );
        assert_eq!(
            detect_record_type(
                "kyc_sheet.csv",
                "phone_number,subscriber_name,father_name,aadhaar,sim_iccid,activation_date"
            ),
            EvidenceRecordType::Caf
        );
        assert_eq!(
            detect_record_type(
                "acct_dump.csv",
                "txn_date,narration,debit,credit,balance,ifsc,upi"
            ),
            EvidenceRecordType::BankStatement
        );
        assert_eq!(
            detect_record_type("notes.txt", "random observation text"),
            EvidenceRecordType::Other
        );
    }
}
