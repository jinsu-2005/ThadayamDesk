//! Template-driven versioned document generator enforcing:
//! - FR-4.3: Exact forensic metadata differentiation (`REPORT` vs `LETTER`/`EMAIL_DRAFT`)
//! - FR-4.4 & FR-12.6: Strict output-folder isolation (never writes inside evidence folder)
//!   and monotonic non-overwriting versioning (`_v1`, `_v2`, `_v3`, ...)
//! - FR-12.3: Missing mandatory fields check (`GenerateDocumentResult::MissingFields`)
//! - FR-15.9: `DOC_GENERATE` audit logging with `model_version` and generated file SHA-256

use chrono::{Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

use crate::contracts::{
    GenerateDocumentInput, GenerateDocumentResult, GeneratedDocumentItem, SourceFileHashEntry,
    UserRole, MANDATORY_REPORT_DISCLAIMER,
};
use crate::documents::docx_writer::{write_docx_bytes, DocumentRenderPayload};
use crate::documents::email_writer::write_email_draft_bytes;
use crate::documents::pdf_writer::write_pdf_bytes;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::chat_orchestrator::append_audit_event;
use crate::llm::service::LlmProviderMetadata;
use crate::templates::{get_template_by_id, render_template_strict};

/// Authenticated IO generating case documents.
#[derive(Debug, Clone)]
pub struct DocumentActor {
    pub user_id: Uuid,
    pub username: String,
    pub full_name: String,
    pub badge_number: Option<String>,
    pub role: UserRole,
}

fn sanitize_filename_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_underscore = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_underscore = false;
        } else if !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "document".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn normalize_path_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Ensures `output_dir` is strictly outside `evidence_dir` (FR-4.1, FR-4.4, FR-12.6).
fn ensure_output_outside_evidence(output_dir: &Path, evidence_dir: Option<&str>) -> AppResult<()> {
    let Some(ev_str) = evidence_dir.filter(|s| !s.trim().is_empty()) else {
        return Ok(());
    };
    let ev_path = Path::new(ev_str);
    let norm_out =
        std::fs::canonicalize(output_dir).unwrap_or_else(|_| normalize_path_lexical(output_dir));
    let norm_ev =
        std::fs::canonicalize(ev_path).unwrap_or_else(|_| normalize_path_lexical(ev_path));

    let out_str = norm_out.to_string_lossy().to_ascii_lowercase();
    let ev_norm_str = norm_ev.to_string_lossy().to_ascii_lowercase();

    if out_str == ev_norm_str || norm_out.starts_with(&norm_ev) {
        return Err(AppError::new(
            ErrorCode::EvidenceReadOnlyViolation,
            "Output folder cannot be identical to or nested inside the read-only case evidence folder (FR-4.1, FR-12.6).",
        )
        .with_ta(
            "வெளியீட்டு கோப்புறை படிக்க மட்டுமே அனுமதிக்கப்பட்ட ஆதாரக் கோப்புறைக்குள் இருக்கக் கூடாது.",
        ));
    }

    Ok(())
}

fn validate_formats_for_category(category: &str, formats: &[String]) -> AppResult<Vec<String>> {
    if !matches!(category, "REPORT" | "LETTER" | "EMAIL_DRAFT") {
        return Err(AppError::validation(
            "category",
            "Document category must be REPORT, LETTER, or EMAIL_DRAFT.",
        ));
    }
    if formats.is_empty() {
        return Err(AppError::validation(
            "formats",
            "At least one output format must be selected.",
        ));
    }

    let mut deduped = Vec::new();
    for raw in formats {
        let fmt = raw.trim().to_ascii_uppercase();
        match (category, fmt.as_str()) {
            ("REPORT" | "LETTER", "DOCX" | "PDF") => {}
            ("EMAIL_DRAFT", "TXT") => {}
            _ => {
                return Err(AppError::validation(
                    "formats",
                    format!(
                        "Format '{fmt}' is not valid for category '{category}'. REPORT/LETTER support DOCX/PDF; EMAIL_DRAFT supports TXT only."
                    ),
                ));
            }
        }
        if !deduped.contains(&fmt) {
            deduped.push(fmt);
        }
    }
    Ok(deduped)
}

pub struct DocumentGenerator;

impl DocumentGenerator {
    /// Generates one or more versioned document files (DOCX, PDF, or TXT) strictly inside
    /// the case's managed `output_folder_path`, enforcing FR-4.3, FR-4.4, FR-12.3, FR-12.6, and FR-15.9.
    pub async fn generate(
        pool: &PgPool,
        actor: &DocumentActor,
        model_info: &LlmProviderMetadata,
        input: GenerateDocumentInput,
    ) -> AppResult<GenerateDocumentResult> {
        if actor.role != UserRole::Io {
            return Err(AppError::forbidden_role("document:generate"));
        }
        if input.title.trim().is_empty() {
            return Err(AppError::validation(
                "title",
                "Document title cannot be empty.",
            ));
        }
        let formats = validate_formats_for_category(&input.category, &input.formats)?;

        // 1. Load case metadata and folders
        let case_row = sqlx::query(
            r#"
            SELECT crime_number, incident_date, police_station, district, description,
                   evidence_folder_path, output_folder_path
            FROM cases
            WHERE id = $1
            "#,
        )
        .bind(input.case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("Case '{}' not found.", input.case_id),
            )
        })?;

        let crime_number: String = case_row.get("crime_number");
        let incident_date: NaiveDate = case_row.get("incident_date");
        let police_station: String = case_row.get("police_station");
        let district: String = case_row.get("district");
        let description: String = case_row.get("description");
        let evidence_folder_path: Option<String> = case_row.get("evidence_folder_path");
        let output_folder_path: String = case_row.get("output_folder_path");

        if output_folder_path.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::DocumentGenerationFailed,
                "Case output_folder_path is not configured.",
            ));
        }
        let output_dir = PathBuf::from(&output_folder_path);
        std::fs::create_dir_all(&output_dir).map_err(|e| {
            AppError::new(
                ErrorCode::DocumentGenerationFailed,
                format!("Failed to prepare case output directory: {e}"),
            )
        })?;
        ensure_output_outside_evidence(&output_dir, evidence_folder_path.as_deref())?;

        // 2. Resolve template body (saved template or ad-hoc body)
        let template_body = if let Some(tpl_id) = input.template_id {
            let tpl = get_template_by_id(pool, tpl_id).await?;
            tpl.template_body
        } else if let Some(ad_hoc) = input.ad_hoc_template_body.as_deref() {
            if ad_hoc.trim().is_empty() {
                return Err(AppError::validation(
                    "adHocTemplateBody",
                    "Template body cannot be empty.",
                ));
            }
            ad_hoc.to_string()
        } else {
            return Err(AppError::validation(
                "templateId",
                "Either templateId or adHocTemplateBody must be provided.",
            ));
        };

        // 3. Auto-populate known case & officer metadata; apply explicit field_overrides
        let mut field_values: HashMap<String, String> = HashMap::new();
        field_values.insert("crime_number".into(), crime_number.clone());
        field_values.insert("police_station".into(), police_station.clone());
        field_values.insert("district".into(), district.clone());
        field_values.insert("incident_date".into(), incident_date.to_string());
        field_values.insert("case_description".into(), description.clone());
        field_values.insert("officer_name".into(), actor.full_name.clone());
        field_values.insert("officer_username".into(), actor.username.clone());
        if let Some(badge) = actor
            .badge_number
            .as_deref()
            .filter(|b| !b.trim().is_empty())
        {
            field_values.insert("officer_badge".into(), badge.trim().to_string());
        }

        // For REPORT templates, auto-populate evidence_findings summary if not explicitly overridden
        if input.category == "REPORT" && !input.field_overrides.contains_key("evidence_findings") {
            let cdr_cnt: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM cdr_records WHERE case_id = $1")
                    .bind(input.case_id)
                    .fetch_one(pool)
                    .await?;
            let ipdr_cnt: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM ipdr_records WHERE case_id = $1")
                    .bind(input.case_id)
                    .fetch_one(pool)
                    .await?;
            let caf_cnt: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM caf_records WHERE case_id = $1")
                    .bind(input.case_id)
                    .fetch_one(pool)
                    .await?;
            let bank_cnt: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM bank_transactions WHERE case_id = $1")
                    .bind(input.case_id)
                    .fetch_one(pool)
                    .await?;
            if cdr_cnt + ipdr_cnt + caf_cnt + bank_cnt > 0 {
                field_values.insert(
                    "evidence_findings".into(),
                    format!(
                        "Structured digital records imported for Case {crime_number}: CDR={cdr_cnt}, IPDR={ipdr_cnt}, CAF={caf_cnt}, Bank Transactions={bank_cnt}."
                    ),
                );
            }
        }

        for (k, v) in &input.field_overrides {
            field_values.insert(k.clone(), v.clone());
        }

        // 4. Strict placeholder check (FR-12.3): return MissingFields if ANY mandatory field is unfilled
        let rendered_body = match render_template_strict(&template_body, &field_values) {
            Ok(rendered) => rendered,
            Err(missing_fields) => {
                let list_str = missing_fields.join(", ");
                return Ok(GenerateDocumentResult::MissingFields {
                    missing_fields,
                    prompt_message: format!(
                        "Please provide the following required fields before generating the document: {list_str}."
                    ),
                    prompt_message_ta: format!(
                        "ஆவணத்தை உருவாக்குவதற்கு முன் பின்வரும் கட்டாய விவரங்களை உள்ளிடவும்: {list_str}."
                    ),
                });
            }
        };

        // 5. Enforce FR-4.3 conditional source hashes & disclaimer
        let is_report = input.category == "REPORT";
        let disclaimer_included = is_report;
        let source_file_hashes: Vec<SourceFileHashEntry> = if is_report {
            let rows = if let Some(ref ids) = input.source_file_ids {
                if !ids.is_empty() {
                    sqlx::query(
                        r#"
                        SELECT id, file_name, sha256_hash
                        FROM evidence_files
                        WHERE case_id = $1 AND id = ANY($2)
                        ORDER BY file_name ASC
                        "#,
                    )
                    .bind(input.case_id)
                    .bind(ids)
                    .fetch_all(pool)
                    .await?
                } else {
                    sqlx::query(
                        r#"
                        SELECT id, file_name, sha256_hash
                        FROM evidence_files
                        WHERE case_id = $1
                        ORDER BY file_name ASC
                        "#,
                    )
                    .bind(input.case_id)
                    .fetch_all(pool)
                    .await?
                }
            } else {
                sqlx::query(
                    r#"
                    SELECT id, file_name, sha256_hash
                    FROM evidence_files
                    WHERE case_id = $1
                    ORDER BY file_name ASC
                    "#,
                )
                .bind(input.case_id)
                .fetch_all(pool)
                .await?
            };
            rows.into_iter()
                .map(|r| SourceFileHashEntry {
                    evidence_file_id: r.get("id"),
                    file_name: r.get("file_name"),
                    sha256_hash: r.get("sha256_hash"),
                })
                .collect()
        } else {
            // FR-4.3: LETTER and EMAIL_DRAFT MUST NOT include source file names or SHA-256 hashes
            Vec::new()
        };

        // 6. Generate each format with non-overwriting monotonic versioning (FR-4.4, FR-12.6)
        let title_trimmed = input.title.trim().to_string();
        let crime_slug = sanitize_filename_segment(&crime_number);
        let title_slug = sanitize_filename_segment(&title_trimmed);
        let now_utc = Utc::now();
        let now_ist = now_utc + Duration::minutes(330);
        let utc_str = format!("{} UTC", now_utc.format("%Y-%m-%d %H:%M:%S"));
        let ist_str = format!("{} IST", now_ist.format("%Y-%m-%d %H:%M:%S"));

        let mut generated_items = Vec::with_capacity(formats.len());

        for format in formats {
            let next_version: i32 = sqlx::query_scalar(
                r#"
                SELECT COALESCE(MAX(version), 0) + 1
                FROM generated_documents
                WHERE case_id = $1 AND title = $2 AND format = $3
                "#,
            )
            .bind(input.case_id)
            .bind(&title_trimmed)
            .bind(&format)
            .fetch_one(pool)
            .await?;

            let ext = match format.as_str() {
                "DOCX" => "docx",
                "PDF" => "pdf",
                "TXT" => "txt",
                _ => unreachable!(),
            };
            let file_name = format!("{crime_slug}_{title_slug}_v{next_version}.{ext}");
            let target_path = output_dir.join(&file_name);

            if target_path.exists() {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!(
                        "Refusing to overwrite existing versioned output file '{}' (FR-4.4).",
                        target_path.display()
                    ),
                ));
            }

            let payload = DocumentRenderPayload {
                title: title_trimmed.clone(),
                doc_type: input.category.clone(),
                crime_number: crime_number.clone(),
                police_station: police_station.clone(),
                district: district.clone(),
                version: next_version,
                generated_by_username: actor.username.clone(),
                generated_by_full_name: actor.full_name.clone(),
                generated_at_utc: utc_str.clone(),
                generated_at_ist: ist_str.clone(),
                body_text: rendered_body.clone(),
                source_file_hashes: source_file_hashes.clone(),
                disclaimer_included,
            };

            let bytes: Vec<u8> = match format.as_str() {
                "DOCX" => write_docx_bytes(&payload)?,
                "PDF" => write_pdf_bytes(&payload)?,
                "TXT" => write_email_draft_bytes(&payload),
                _ => unreachable!(),
            };

            std::fs::write(&target_path, &bytes).map_err(|e| {
                AppError::new(
                    ErrorCode::DocumentGenerationFailed,
                    format!("Failed writing generated document to disk: {e}"),
                )
            })?;

            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let doc_sha256 = hex::encode(hasher.finalize());

            let doc_id = Uuid::new_v4();
            let file_path_str = target_path.to_string_lossy().to_string();
            let source_hashes_json =
                serde_json::to_value(&source_file_hashes).unwrap_or(Value::Array(vec![]));

            sqlx::query(
                r#"
                INSERT INTO generated_documents (
                    id, case_id, template_id, doc_type, format, title, version,
                    file_path, sha256_hash, source_file_hashes_json,
                    disclaimer_included, generated_by, model_name, model_version, created_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
                "#,
            )
            .bind(doc_id)
            .bind(input.case_id)
            .bind(input.template_id)
            .bind(&input.category)
            .bind(&format)
            .bind(&title_trimmed)
            .bind(next_version)
            .bind(&file_path_str)
            .bind(&doc_sha256)
            .bind(&source_hashes_json)
            .bind(disclaimer_included)
            .bind(actor.user_id)
            .bind(&model_info.model_name)
            .bind(&model_info.version)
            .bind(now_utc)
            .execute(pool)
            .await?;

            let model_tag = model_info.audit_version_tag();
            append_audit_event(
                pool,
                "DOC_GENERATE",
                Some(actor.user_id),
                &actor.username,
                Some(actor.role),
                Some(input.case_id),
                Some(&file_name),
                Some(&model_tag),
                json!({
                    "documentId": doc_id,
                    "docType": input.category,
                    "format": format,
                    "title": title_trimmed,
                    "version": next_version,
                    "sha256Hash": doc_sha256,
                    "disclaimerIncluded": disclaimer_included,
                    "sourceFileCount": source_file_hashes.len()
                }),
            )
            .await?;

            let preview_text = if format == "TXT" {
                String::from_utf8_lossy(&bytes).into_owned()
            } else if disclaimer_included {
                let mut lines = vec![
                    format!("Case No.: {crime_number} | Station: {police_station} ({district})"),
                    format!(
                        "Generated By: {} ({}) | Timestamp: {utc_str} ({ist_str})",
                        actor.username, actor.full_name
                    ),
                    String::new(),
                    rendered_body.clone(),
                    String::new(),
                    "Source Evidence Integrity (SHA-256):".to_string(),
                ];
                for sf in &source_file_hashes {
                    lines.push(format!("- {}: {}", sf.file_name, sf.sha256_hash));
                }
                lines.push(String::new());
                lines.push(MANDATORY_REPORT_DISCLAIMER.to_string());
                lines.join("\n")
            } else {
                format!(
                    "Case No.: {crime_number} | Generated By: {} | Timestamp: {utc_str} ({ist_str})\n\n{}",
                    actor.username, rendered_body
                )
            };

            generated_items.push(GeneratedDocumentItem {
                id: doc_id,
                case_id: input.case_id,
                template_id: input.template_id,
                doc_type: input.category.clone(),
                format,
                title: title_trimmed.clone(),
                version: next_version,
                file_path: file_path_str,
                sha256_hash: doc_sha256,
                source_file_hashes: source_file_hashes.clone(),
                disclaimer_included,
                generated_by_username: actor.username.clone(),
                model_name: model_info.model_name.clone(),
                model_version: model_info.version.clone(),
                preview_text,
                created_at: now_utc,
            });
        }

        sqlx::query("UPDATE cases SET last_activity_at = NOW(), updated_at = NOW() WHERE id = $1")
            .bind(input.case_id)
            .execute(pool)
            .await?;

        Ok(GenerateDocumentResult::Generated {
            documents: generated_items,
        })
    }

    /// Lists all generated document versions for a case strictly `WHERE case_id = $1`.
    pub async fn list_for_case(
        pool: &PgPool,
        case_id: Uuid,
    ) -> AppResult<Vec<GeneratedDocumentItem>> {
        let rows = sqlx::query(
            r#"
            SELECT g.id, g.case_id, g.template_id, g.doc_type, g.format, g.title,
                   g.version, g.file_path, g.sha256_hash, g.source_file_hashes_json,
                   g.disclaimer_included, u.username AS generated_by_username,
                   g.model_name, g.model_version, g.created_at
            FROM generated_documents g
            JOIN users u ON u.id = g.generated_by
            WHERE g.case_id = $1
            ORDER BY g.created_at DESC, g.version DESC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let hashes_val: Value = r.get("source_file_hashes_json");
                let source_file_hashes: Vec<SourceFileHashEntry> =
                    serde_json::from_value(hashes_val).unwrap_or_default();
                let format: String = r.get("format");
                let file_path: String = r.get("file_path");
                let preview_text = if format == "TXT" {
                    std::fs::read_to_string(&file_path).unwrap_or_default()
                } else {
                    format!(
                        "{} (v{}, {}) — {}",
                        r.get::<String, _>("title"),
                        r.get::<i32, _>("version"),
                        format,
                        file_path
                    )
                };
                GeneratedDocumentItem {
                    id: r.get("id"),
                    case_id: r.get("case_id"),
                    template_id: r.get("template_id"),
                    doc_type: r.get("doc_type"),
                    format,
                    title: r.get("title"),
                    version: r.get("version"),
                    file_path,
                    sha256_hash: r.get("sha256_hash"),
                    source_file_hashes,
                    disclaimer_included: r.get("disclaimer_included"),
                    generated_by_username: r.get("generated_by_username"),
                    model_name: r.get("model_name"),
                    model_version: r.get("model_version"),
                    preview_text,
                    created_at: r.get("created_at"),
                }
            })
            .collect())
    }
}
