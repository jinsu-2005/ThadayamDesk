//! Module owned by Agent 4 (LLM Adapter & Documents — feat/llm-adapter-docs).
//! Reusable document templates, built-in starter templates, PostgreSQL CRUD,
//! and strict `{{placeholder}}` extraction & validation (FR-12.2, FR-12.3).

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use uuid::Uuid;

use crate::contracts::{DocumentTemplateItem, SaveTemplateInput};
use crate::error::{AppError, AppResult, ErrorCode};

static PLACEHOLDER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\{\{\s*([a-zA-Z0-9_]+)\s*\}\}").expect("valid placeholder regex"));

static ANY_UNFILLED_MARKER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\{\{[^}]*\}\}").expect("valid unfilled placeholder regex"));

/// Extracts unique `{{placeholder}}` field names in deterministic order of first appearance.
pub fn extract_placeholders(template_body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for cap in PLACEHOLDER_RE.captures_iter(template_body) {
        let name = cap[1].to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Strictly renders a template body with the provided field values.
///
/// Enforces FR-12.3:
/// - If ANY placeholder in `template_body` is absent from `values` or blank after trimming,
///   returns `Err(missing_fields)` listing EVERY unfilled mandatory placeholder.
/// - Guarantees that ZERO `{{...}}` placeholder text remains in the rendered output.
pub fn render_template_strict(
    template_body: &str,
    values: &HashMap<String, String>,
) -> Result<String, Vec<String>> {
    let required = extract_placeholders(template_body);
    let mut missing = Vec::new();

    for key in &required {
        match values.get(key) {
            Some(val) if !val.trim().is_empty() => {}
            _ => missing.push(key.clone()),
        }
    }

    if !missing.is_empty() {
        return Err(missing);
    }

    let rendered = PLACEHOLDER_RE
        .replace_all(template_body, |caps: &regex::Captures| {
            let key = &caps[1];
            values
                .get(key)
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        })
        .into_owned();

    // Defensive check: reject if malformed braces like `{{}}` remained
    if ANY_UNFILLED_MARKER_RE.is_match(&rendered) {
        return Err(vec!["malformed_placeholder".to_string()]);
    }

    Ok(rendered)
}

/// Returns the 3 built-in starter templates seeded on first use (FR-12.2):
/// 1. Telecom Operator Notice Letter (`LETTER`)
/// 2. Case Investigation Summary Report (`REPORT` — bilingual headings)
/// 3. Bank Nodal Officer Freeze / KYC Request Email Draft (`EMAIL_DRAFT`)
pub fn built_in_templates() -> Vec<SaveTemplateInput> {
    vec![
        SaveTemplateInput {
            name: "Telecom Operator Notice Letter (Sec 94 BNSS)".to_string(),
            category: "LETTER".to_string(),
            target_org: Some("Telecom Operator (Airtel / Jio / Vi / BSNL)".to_string()),
            language: "en".to_string(),
            template_body: concat!(
                "REQUISITION UNDER SECTION 94 OF BHARATIYA NAGARIK SURAKSHA SANHITA (BNSS), 2023\n\n",
                "From:\n",
                "{{officer_name}} (Badge No: {{officer_badge}})\n",
                "Investigating Officer, {{police_station}}, {{district}}\n\n",
                "To:\n",
                "The Nodal Officer,\n",
                "{{operator_name}}\n\n",
                "Subject: Urgent Requisition for CDR, CAF, IPDR & Tower Details — Crime No. {{crime_number}}\n\n",
                "Sir / Madam,\n\n",
                "A cyber crime case has been registered at {{police_station}}, {{district}} vide Crime No. {{crime_number}} ",
                "(Incident Date: {{incident_date}}). In connection with the investigation of this case, you are requested to furnish ",
                "certified Call Detail Records (CDR), Customer Acquisition Form (CAF) with KYC documents, and IPDR logs for mobile number ",
                "{{target_phone}} for the period from {{date_from}} to {{date_to}}.\n\n",
                "Kindly treat this requisition as urgent and forward the records in standard digital format along with the ",
                "certificate under Section 63 of the Bharatiya Sakshya Adhiniyam (BSA), 2023.\n\n",
                "Yours faithfully,\n",
                "{{officer_name}}\n",
                "Badge No: {{officer_badge}}\n",
                "{{police_station}}, {{district}}"
            )
            .to_string(),
        },
        SaveTemplateInput {
            name: "Case Investigation Summary Report (Bilingual)".to_string(),
            category: "REPORT".to_string(),
            target_org: None,
            language: "ta-en".to_string(),
            template_body: concat!(
                "CASE INVESTIGATION SUMMARY REPORT / வழக்கு விசாரணை சுருக்க அறிக்கை\n\n",
                "1. Case Particulars / வழக்கு விவரங்கள்:\n",
                "Crime Number / குற்ற எண்: {{crime_number}}\n",
                "Police Station / காவல் நிலையம்: {{police_station}}\n",
                "District / மாவட்டம்: {{district}}\n",
                "Incident Date / நிகழ்வு தேதி: {{incident_date}}\n\n",
                "2. Case Brief / வழக்கு சுருக்கம்:\n",
                "{{case_description}}\n\n",
                "3. Digital Evidence Findings / மின்னணு ஆதாரக் கண்டுபிடிப்புகள்:\n",
                "{{evidence_findings}}\n\n",
                "4. Investigating Officer / விசாரணை அதிகாரி:\n",
                "Name / பெயர்: {{officer_name}}\n",
                "Badge Number / பதக்க எண்: {{officer_badge}}"
            )
            .to_string(),
        },
        SaveTemplateInput {
            name: "Bank Nodal Officer Freeze / KYC Request Email Draft".to_string(),
            category: "EMAIL_DRAFT".to_string(),
            target_org: Some("Bank Nodal Officer".to_string()),
            language: "en".to_string(),
            template_body: concat!(
                "To: {{nodal_email}}\n",
                "Subject: Urgent Police Request — Account Freeze & KYC Details (Crime No. {{crime_number}})\n\n",
                "Respected Nodal Officer, {{bank_name}},\n\n",
                "With reference to Crime No. {{crime_number}} registered at {{police_station}}, {{district}} ",
                "(Incident Date: {{incident_date}}), it is requested to immediately place a debit freeze / lien on the disputed amount ",
                "of INR {{disputed_amount}} transferred via transaction reference {{transaction_ref}} involving account number {{account_number}}.\n\n",
                "Please also furnish the complete Account Opening Form (KYC), linked mobile number, statement of account, and ",
                "digital login IP/device logs for further investigation.\n\n",
                "Regards,\n",
                "{{officer_name}} (Badge: {{officer_badge}})\n",
                "{{police_station}}, {{district}}"
            )
            .to_string(),
        },
    ]
}

fn validate_template_input(input: &SaveTemplateInput) -> AppResult<()> {
    if input.name.trim().is_empty() {
        return Err(AppError::validation(
            "name",
            "Template name cannot be empty.",
        ));
    }
    if !matches!(input.category.as_str(), "REPORT" | "LETTER" | "EMAIL_DRAFT") {
        return Err(AppError::validation(
            "category",
            "Template category must be REPORT, LETTER, or EMAIL_DRAFT.",
        ));
    }
    if !matches!(input.language.as_str(), "en" | "ta" | "ta-en") {
        return Err(AppError::validation(
            "language",
            "Template language must be 'en', 'ta', or 'ta-en'.",
        ));
    }
    if input.template_body.trim().is_empty() {
        return Err(AppError::validation(
            "templateBody",
            "Template body cannot be empty.",
        ));
    }
    Ok(())
}

/// Seeds the 3 built-in starter templates cleanly if `document_templates` is currently empty.
pub async fn seed_builtin_templates_if_empty(
    pool: &PgPool,
    uploaded_by: Uuid,
) -> AppResult<Vec<DocumentTemplateItem>> {
    let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM document_templates")
        .fetch_one(pool)
        .await?;
    if existing_count > 0 {
        return list_templates(pool, None).await;
    }

    for tpl in built_in_templates() {
        save_template(pool, uploaded_by, tpl).await?;
    }

    list_templates(pool, None).await
}

/// Lists all saved document templates; optionally seeds built-in templates on first use.
pub async fn list_templates(
    pool: &PgPool,
    seed_user_id: Option<Uuid>,
) -> AppResult<Vec<DocumentTemplateItem>> {
    if let Some(uid) = seed_user_id {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM document_templates")
            .fetch_one(pool)
            .await?;
        if count == 0 {
            for tpl in built_in_templates() {
                save_template(pool, uid, tpl).await?;
            }
        }
    }

    let rows = sqlx::query(
        r#"
        SELECT id, name, category, target_org, language, template_body, placeholders_json, created_at
        FROM document_templates
        ORDER BY created_at ASC, name ASC
        "#,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let ph_val: Value = r.get("placeholders_json");
            let placeholders: Vec<String> = serde_json::from_value(ph_val).unwrap_or_default();
            DocumentTemplateItem {
                id: r.get("id"),
                name: r.get("name"),
                category: r.get("category"),
                target_org: r.get("target_org"),
                language: r.get("language"),
                template_body: r.get("template_body"),
                placeholders,
                created_at: r.get("created_at"),
            }
        })
        .collect())
}

/// Fetches a single template by ID from PostgreSQL.
pub async fn get_template_by_id(
    pool: &PgPool,
    template_id: Uuid,
) -> AppResult<DocumentTemplateItem> {
    let row = sqlx::query(
        r#"
        SELECT id, name, category, target_org, language, template_body, placeholders_json, created_at
        FROM document_templates
        WHERE id = $1
        "#,
    )
    .bind(template_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("Document template '{template_id}' not found."),
        )
        .with_ta("ஆவண வார்ப்புரு காணப்படவில்லை.")
    })?;

    let ph_val: Value = row.get("placeholders_json");
    let placeholders: Vec<String> = serde_json::from_value(ph_val).unwrap_or_default();
    Ok(DocumentTemplateItem {
        id: row.get("id"),
        name: row.get("name"),
        category: row.get("category"),
        target_org: row.get("target_org"),
        language: row.get("language"),
        template_body: row.get("template_body"),
        placeholders,
        created_at: row.get("created_at"),
    })
}

/// Persists a reusable template into PostgreSQL `document_templates` (FR-12.2).
pub async fn save_template(
    pool: &PgPool,
    uploaded_by: Uuid,
    input: SaveTemplateInput,
) -> AppResult<DocumentTemplateItem> {
    validate_template_input(&input)?;
    let placeholders = extract_placeholders(&input.template_body);
    let placeholders_json = serde_json::to_value(&placeholders).unwrap_or(Value::Array(vec![]));
    let id = Uuid::new_v4();

    let created_at = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        r#"
        INSERT INTO document_templates (
            id, name, category, target_org, language, template_body, placeholders_json, uploaded_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING created_at
        "#,
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(&input.category)
    .bind(input.target_org.as_deref().map(str::trim))
    .bind(&input.language)
    .bind(&input.template_body)
    .bind(&placeholders_json)
    .bind(uploaded_by)
    .fetch_one(pool)
    .await?;

    Ok(DocumentTemplateItem {
        id,
        name: input.name.trim().to_string(),
        category: input.category,
        target_org: input.target_org.map(|s| s.trim().to_string()),
        language: input.language,
        template_body: input.template_body,
        placeholders,
        created_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_unique_placeholders_in_order() {
        let body = "Case {{crime_number}} at {{ police_station }} — ref {{crime_number}} for {{target_phone}}.";
        let ph = extract_placeholders(body);
        assert_eq!(ph, vec!["crime_number", "police_station", "target_phone"]);
    }

    #[test]
    fn strict_renderer_reports_every_missing_placeholder() {
        let body = "To {{operator_name}} for {{target_phone}} from {{date_from}} to {{date_to}}.";
        let mut vals = HashMap::new();
        vals.insert("operator_name".into(), "Airtel".into());
        vals.insert("date_from".into(), "   ".into()); // blank counts as missing!

        let err = render_template_strict(body, &vals).unwrap_err();
        assert_eq!(err, vec!["target_phone", "date_from", "date_to"]);

        vals.insert("target_phone".into(), "9876543210".into());
        vals.insert("date_from".into(), "2026-01-01".into());
        vals.insert("date_to".into(), "2026-01-31".into());
        let ok = render_template_strict(body, &vals).unwrap();
        assert!(!ok.contains("{{"));
        assert!(!ok.contains("}}"));
        assert!(ok.contains("Airtel"));
        assert!(ok.contains("9876543210"));
    }
}
