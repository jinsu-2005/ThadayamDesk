//! FR-15.6 Anonymised Case Export with deterministic pseudonymous PII redaction.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use chrono::{DateTime, NaiveDate, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::audit::{event_types, AuditEventInput, AuditService};
use crate::contracts::{AnonymisedExportResult, UserAccount, UserRole};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::integrity::{compute_file_sha256_readonly, display_clean_path};

static PHONE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:\+?91[\s\-]?|0)?[6-9]\d{9}\b").expect("valid phone regex"));
static EMAIL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}").expect("valid email regex")
});
static PAN_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b[A-Z]{5}\d{4}[A-Z]\b").expect("valid pan regex"));
static AADHAAR_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b\d{4}[\s\-]?\d{4}[\s\-]?\d{4}\b").expect("valid aadhaar regex"));
static LONG_ACCOUNT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b\d{9,18}\b").expect("valid account regex"));
static IPV4_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(?:(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\.){3}(?:25[0-5]|2[0-4]\d|[01]?\d\d?)\b")
        .expect("valid ipv4 regex")
});

/// Deterministic per-export pseudonymous redactor so identical entities across
/// CDR, IPDR, CAF, and bank tables receive identical tokens without leaking PII.
#[derive(Default)]
pub struct PiiRedactor {
    phones: HashMap<String, String>,
    names: HashMap<String, String>,
    addresses: HashMap<String, String>,
    ids: HashMap<String, String>,
    accounts: HashMap<String, String>,
    narrations: HashMap<String, String>,
    devices: HashMap<String, String>,
    ips: HashMap<String, String>,
    generic: HashMap<(String, String), String>,
    generic_counters: HashMap<String, usize>,
    pub redacted_field_count: usize,
}

impl PiiRedactor {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize_phone_key(raw: &str) -> String {
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 10 {
            let tail = &digits[digits.len() - 10..];
            if tail.starts_with(['6', '7', '8', '9']) {
                return tail.to_string();
            }
        }
        raw.trim().to_ascii_lowercase()
    }

    fn normalize_text_key(raw: &str) -> String {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    }

    fn assign_token(map: &mut HashMap<String, String>, key: String, prefix: &str) -> String {
        if let Some(existing) = map.get(&key) {
            return existing.clone();
        }
        let next_idx = map.len() + 1;
        let token = format!("[REDACTED_{prefix}_{next_idx:02}]");
        map.insert(key, token.clone());
        token
    }

    pub fn redact_phone(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = Self::normalize_phone_key(raw);
        Self::assign_token(&mut self.phones, key, "PHONE")
    }

    pub fn redact_name(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = Self::normalize_text_key(raw);
        Self::assign_token(&mut self.names, key, "NAME")
    }

    pub fn redact_address(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = Self::normalize_text_key(raw);
        Self::assign_token(&mut self.addresses, key, "ADDRESS")
    }

    pub fn redact_id(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        Self::assign_token(&mut self.ids, key, "ID")
    }

    pub fn redact_account(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        Self::assign_token(&mut self.accounts, key, "ACCOUNT")
    }

    pub fn redact_narration(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = Self::normalize_text_key(raw);
        Self::assign_token(&mut self.narrations, key, "NARRATION")
    }

    pub fn redact_device(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = raw.trim().to_ascii_uppercase();
        Self::assign_token(&mut self.devices, key, "DEVICE")
    }

    pub fn redact_ip(&mut self, raw: &str) -> String {
        self.redacted_field_count += 1;
        let key = raw.trim().to_ascii_lowercase();
        Self::assign_token(&mut self.ips, key, "IP")
    }

    pub fn redact_category(&mut self, category: &str, raw: &str) -> String {
        self.redacted_field_count += 1;
        let cat = category.to_ascii_uppercase();
        let key = (cat.clone(), Self::normalize_text_key(raw));
        if let Some(existing) = self.generic.get(&key) {
            return existing.clone();
        }
        let counter = self.generic_counters.entry(cat.clone()).or_insert(0);
        *counter += 1;
        let token = format!("[REDACTED_{cat}_{:02}]", *counter);
        self.generic.insert(key, token.clone());
        token
    }

    pub fn redact_opt_phone(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_phone(s))
    }

    pub fn redact_opt_name(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_name(s))
    }

    pub fn redact_opt_address(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_address(s))
    }

    pub fn redact_opt_id(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_id(s))
    }

    pub fn redact_opt_account(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_account(s))
    }

    pub fn redact_opt_device(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_device(s))
    }

    pub fn redact_opt_ip(&mut self, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_ip(s))
    }

    pub fn redact_opt_category(&mut self, category: &str, opt: Option<&str>) -> Option<String> {
        opt.filter(|s| !s.trim().is_empty())
            .map(|s| self.redact_category(category, s))
    }

    /// Scrubs structured PII patterns (phones, emails, PAN, Aadhaar, accounts, IPv4)
    /// from arbitrary free-text strings using deterministic tokens.
    pub fn scrub_free_text(&mut self, text: &str) -> String {
        let mut result = text.to_string();

        let email_matches: Vec<String> = EMAIL_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in email_matches {
            let tok = self.redact_category("EMAIL", &m);
            result = result.replace(&m, &tok);
        }

        let phone_matches: Vec<String> = PHONE_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in phone_matches {
            let tok = self.redact_phone(&m);
            result = result.replace(&m, &tok);
        }

        let pan_matches: Vec<String> = PAN_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in pan_matches {
            let tok = self.redact_id(&m);
            result = result.replace(&m, &tok);
        }

        let aadhaar_matches: Vec<String> = AADHAAR_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in aadhaar_matches {
            let tok = self.redact_id(&m);
            result = result.replace(&m, &tok);
        }

        let ip_matches: Vec<String> = IPV4_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in ip_matches {
            let tok = self.redact_ip(&m);
            result = result.replace(&m, &tok);
        }

        let acct_matches: Vec<String> = LONG_ACCOUNT_REGEX
            .find_iter(&result)
            .map(|m| m.as_str().to_string())
            .collect();
        for m in acct_matches {
            let tok = self.redact_account(&m);
            result = result.replace(&m, &tok);
        }

        result
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedExportPayload {
    format_version: String,
    policy: String,
    exported_at: DateTime<Utc>,
    exported_by_role: UserRole,
    case_count: usize,
    redacted_field_count: usize,
    cases: Vec<AnonymisedCaseBundle>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedCaseBundle {
    case_token: String,
    crime_number_token: String,
    incident_date: NaiveDate,
    police_station_token: String,
    district: String,
    status: String,
    description_token: String,
    created_at: DateTime<Utc>,
    evidence_summary: Vec<AnonymisedEvidenceSummary>,
    cdr_records: Vec<AnonymisedCdrRecord>,
    ipdr_records: Vec<AnonymisedIpdrRecord>,
    caf_records: Vec<AnonymisedCafRecord>,
    bank_transactions: Vec<AnonymisedBankTxn>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedEvidenceSummary {
    file_token: String,
    file_format: String,
    confirmed_record_type: String,
    status: String,
    rows_read: i32,
    rows_imported: i32,
    rows_rejected: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedCdrRecord {
    calling_number: String,
    called_number: String,
    call_timestamp: DateTime<Utc>,
    duration_seconds: i32,
    call_type: String,
    imei: Option<String>,
    imsi: Option<String>,
    cell_id: Option<String>,
    operator: Option<String>,
    is_duplicate: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedIpdrRecord {
    subscriber_number: Option<String>,
    source_ip: String,
    source_port: Option<i32>,
    destination_ip: String,
    destination_port: Option<i32>,
    public_ip: Option<String>,
    public_port: Option<i32>,
    nat_type: Option<String>,
    session_start: DateTime<Utc>,
    session_end: Option<DateTime<Utc>>,
    data_volume_bytes: Option<i64>,
    imei: Option<String>,
    is_duplicate: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedCafRecord {
    phone_number: String,
    subscriber_name: Option<String>,
    father_or_spouse_name: Option<String>,
    date_of_birth: Option<String>,
    address: Option<String>,
    id_type: Option<String>,
    id_number: Option<String>,
    sim_iccid: Option<String>,
    imei_at_activation: Option<String>,
    activation_date: Option<String>,
    operator: Option<String>,
    circle: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AnonymisedBankTxn {
    account_number: Option<String>,
    bank_name: Option<String>,
    txn_date: DateTime<Utc>,
    narration: String,
    debit_amount: Option<f64>,
    credit_amount: Option<f64>,
    balance_amount: Option<f64>,
    mode: Option<String>,
    counterparty: Option<String>,
    reference_number: Option<String>,
    is_duplicate: bool,
}

pub async fn export_anonymised_cases_impl(
    pool: &PgPool,
    case_ids: Option<&[Uuid]>,
    output_dir: &Path,
    actor: &UserAccount,
) -> AppResult<AnonymisedExportResult> {
    if actor.role != UserRole::Admin {
        AuditService::record_event(
            pool,
            AuditEventInput::new(event_types::AUTH_DENIED, &actor.username)
                .with_user(actor.id, actor.role)
                .with_details(serde_json::json!({
                    "action": "admin:anonymised_export",
                    "requiredRole": "ADMIN",
                    "actualRole": actor.role.as_db_str()
                })),
        )
        .await?;
        return Err(AppError::forbidden_role("admin:anonymised_export"));
    }

    fs::create_dir_all(output_dir)?;

    let case_rows = match case_ids {
        Some(ids) if !ids.is_empty() => {
            sqlx::query(
                r#"
                SELECT id, crime_number, incident_date, police_station, district,
                       description, status, created_at
                FROM cases
                WHERE id = ANY($1)
                ORDER BY created_at ASC
                "#,
            )
            .bind(ids)
            .fetch_all(pool)
            .await?
        }
        _ => {
            sqlx::query(
                r#"
                SELECT id, crime_number, incident_date, police_station, district,
                       description, status, created_at
                FROM cases
                ORDER BY created_at ASC
                "#,
            )
            .fetch_all(pool)
            .await?
        }
    };

    let mut redactor = PiiRedactor::new();
    let mut bundles = Vec::with_capacity(case_rows.len());

    for row in case_rows {
        let case_id: Uuid = row.try_get("id")?;
        let crime_number: String = row.try_get("crime_number")?;
        let incident_date: NaiveDate = row.try_get("incident_date")?;
        let police_station: String = row.try_get("police_station")?;
        let district: String = row.try_get("district")?;
        let description: String = row.try_get("description")?;
        let status: String = row.try_get("status")?;
        let created_at: DateTime<Utc> = row.try_get("created_at")?;

        let case_token = redactor.redact_category("CASE", &case_id.to_string());
        let crime_number_token = redactor.redact_category("CRIME", &crime_number);
        let police_station_token = redactor.redact_category("STATION", &police_station);
        let description_token = redactor.redact_category("DESCRIPTION", &description);

        let ev_rows = sqlx::query(
            r#"
            SELECT file_name, file_format, confirmed_record_type, status,
                   rows_read, rows_imported, rows_rejected
            FROM evidence_files
            WHERE case_id = $1
            ORDER BY relative_path ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut evidence_summary = Vec::with_capacity(ev_rows.len());
        for ev in ev_rows {
            let fname: String = ev.try_get("file_name")?;
            evidence_summary.push(AnonymisedEvidenceSummary {
                file_token: redactor.redact_category("FILE", &fname),
                file_format: ev.try_get("file_format")?,
                confirmed_record_type: ev.try_get("confirmed_record_type")?,
                status: ev.try_get("status")?,
                rows_read: ev.try_get("rows_read")?,
                rows_imported: ev.try_get("rows_imported")?,
                rows_rejected: ev.try_get("rows_rejected")?,
            });
        }

        let cdr_rows = sqlx::query(
            r#"
            SELECT calling_number, called_number, call_timestamp, duration_seconds,
                   call_type, imei, imsi, cell_id, operator, is_duplicate
            FROM cdr_records
            WHERE case_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut cdr_records = Vec::with_capacity(cdr_rows.len());
        for r in cdr_rows {
            let calling: String = r.try_get("calling_number")?;
            let called: String = r.try_get("called_number")?;
            let imei: Option<String> = r.try_get("imei")?;
            let imsi: Option<String> = r.try_get("imsi")?;

            cdr_records.push(AnonymisedCdrRecord {
                calling_number: redactor.redact_phone(&calling),
                called_number: redactor.redact_phone(&called),
                call_timestamp: r.try_get("call_timestamp")?,
                duration_seconds: r.try_get("duration_seconds")?,
                call_type: r.try_get("call_type")?,
                imei: redactor.redact_opt_device(imei.as_deref()),
                imsi: redactor.redact_opt_device(imsi.as_deref()),
                cell_id: r.try_get("cell_id")?,
                operator: r.try_get("operator")?,
                is_duplicate: r.try_get("is_duplicate")?,
            });
        }

        let ipdr_rows = sqlx::query(
            r#"
            SELECT subscriber_number, source_ip, source_port, destination_ip,
                   destination_port, public_ip, public_port, nat_type,
                   session_start, session_end, data_volume_bytes, imei, is_duplicate
            FROM ipdr_records
            WHERE case_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut ipdr_records = Vec::with_capacity(ipdr_rows.len());
        for r in ipdr_rows {
            let sub: Option<String> = r.try_get("subscriber_number")?;
            let src_ip: String = r.try_get("source_ip")?;
            let dst_ip: String = r.try_get("destination_ip")?;
            let pub_ip: Option<String> = r.try_get("public_ip")?;
            let imei: Option<String> = r.try_get("imei")?;

            ipdr_records.push(AnonymisedIpdrRecord {
                subscriber_number: redactor.redact_opt_phone(sub.as_deref()),
                source_ip: redactor.redact_ip(&src_ip),
                source_port: r.try_get("source_port")?,
                destination_ip: redactor.redact_ip(&dst_ip),
                destination_port: r.try_get("destination_port")?,
                public_ip: redactor.redact_opt_ip(pub_ip.as_deref()),
                public_port: r.try_get("public_port")?,
                nat_type: r.try_get("nat_type")?,
                session_start: r.try_get("session_start")?,
                session_end: r.try_get("session_end")?,
                data_volume_bytes: r.try_get("data_volume_bytes")?,
                imei: redactor.redact_opt_device(imei.as_deref()),
                is_duplicate: r.try_get("is_duplicate")?,
            });
        }

        let caf_rows = sqlx::query(
            r#"
            SELECT phone_number, subscriber_name, father_or_spouse_name, date_of_birth,
                   address, id_type, id_number, sim_iccid, imei_at_activation,
                   activation_date, operator, circle
            FROM caf_records
            WHERE case_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut caf_records = Vec::with_capacity(caf_rows.len());
        for r in caf_rows {
            let phone: String = r.try_get("phone_number")?;
            let sub_name: Option<String> = r.try_get("subscriber_name")?;
            let father: Option<String> = r.try_get("father_or_spouse_name")?;
            let dob: Option<String> = r.try_get("date_of_birth")?;
            let addr: Option<String> = r.try_get("address")?;
            let id_num: Option<String> = r.try_get("id_number")?;
            let iccid: Option<String> = r.try_get("sim_iccid")?;
            let imei: Option<String> = r.try_get("imei_at_activation")?;

            caf_records.push(AnonymisedCafRecord {
                phone_number: redactor.redact_phone(&phone),
                subscriber_name: redactor.redact_opt_name(sub_name.as_deref()),
                father_or_spouse_name: redactor.redact_opt_name(father.as_deref()),
                date_of_birth: redactor.redact_opt_category("DOB", dob.as_deref()),
                address: redactor.redact_opt_address(addr.as_deref()),
                id_type: r.try_get("id_type")?,
                id_number: redactor.redact_opt_id(id_num.as_deref()),
                sim_iccid: redactor.redact_opt_device(iccid.as_deref()),
                imei_at_activation: redactor.redact_opt_device(imei.as_deref()),
                activation_date: r.try_get("activation_date")?,
                operator: r.try_get("operator")?,
                circle: r.try_get("circle")?,
            });
        }

        let bank_rows = sqlx::query(
            r#"
            SELECT account_number, bank_name, txn_date, narration,
                   debit_amount, credit_amount, balance_amount,
                   mode, counterparty, reference_number, is_duplicate
            FROM bank_transactions
            WHERE case_id = $1
            ORDER BY id ASC
            "#,
        )
        .bind(case_id)
        .fetch_all(pool)
        .await?;

        let mut bank_transactions = Vec::with_capacity(bank_rows.len());
        for r in bank_rows {
            let acct: Option<String> = r.try_get("account_number")?;
            let narration: String = r.try_get("narration")?;
            let counterparty: Option<String> = r.try_get("counterparty")?;
            let reference: Option<String> = r.try_get("reference_number")?;
            let debit: Option<Decimal> = r.try_get("debit_amount")?;
            let credit: Option<Decimal> = r.try_get("credit_amount")?;
            let balance: Option<Decimal> = r.try_get("balance_amount")?;

            bank_transactions.push(AnonymisedBankTxn {
                account_number: redactor.redact_opt_account(acct.as_deref()),
                bank_name: r.try_get("bank_name")?,
                txn_date: r.try_get("txn_date")?,
                narration: redactor.redact_narration(&narration),
                debit_amount: debit.and_then(|d| d.to_f64()),
                credit_amount: credit.and_then(|d| d.to_f64()),
                balance_amount: balance.and_then(|d| d.to_f64()),
                mode: r.try_get("mode")?,
                counterparty: redactor.redact_opt_name(counterparty.as_deref()),
                reference_number: redactor.redact_opt_category("REF", reference.as_deref()),
                is_duplicate: r.try_get("is_duplicate")?,
            });
        }

        bundles.push(AnonymisedCaseBundle {
            case_token,
            crime_number_token,
            incident_date,
            police_station_token,
            district,
            status,
            description_token,
            created_at,
            evidence_summary,
            cdr_records,
            ipdr_records,
            caf_records,
            bank_transactions,
        });
    }

    let exported_at = Utc::now();
    let case_count = bundles.len();
    let redacted_field_count = redactor.redacted_field_count;

    let payload = AnonymisedExportPayload {
        format_version: "1.0.0".to_string(),
        policy: "FR-15.6 Deterministic Pseudonymous PII Redaction".to_string(),
        exported_at,
        exported_by_role: actor.role,
        case_count,
        redacted_field_count,
        cases: bundles,
    };

    let file_name = format!(
        "anonymised-export-{}-{}.json",
        exported_at.format("%Y%m%dT%H%M%SZ"),
        &Uuid::new_v4().to_string()[..8]
    );
    let export_path = output_dir.join(file_name);
    let json_bytes = serde_json::to_vec_pretty(&payload).map_err(|err| {
        AppError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize anonymised export: {err}"),
        )
    })?;
    fs::write(&export_path, json_bytes)?;

    let (sha256_hash, _) = compute_file_sha256_readonly(&export_path)?;
    let clean_path = display_clean_path(&export_path);

    AuditService::record_event(
        pool,
        AuditEventInput::new(event_types::ANONYMISED_EXPORT, &actor.username)
            .with_user(actor.id, actor.role)
            .with_source_file_ref(&clean_path)
            .with_details(serde_json::json!({
                "caseCount": case_count,
                "redactedFieldCount": redacted_field_count,
                "sha256Hash": sha256_hash
            })),
    )
    .await?;

    Ok(AnonymisedExportResult {
        export_path: clean_path,
        case_count,
        redacted_field_count,
        sha256_hash,
        exported_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redactor_assigns_deterministic_pseudonyms_and_scrubs_pii() {
        let mut r = PiiRedactor::new();
        assert_eq!(r.redact_phone("+91 9840012345"), "[REDACTED_PHONE_01]");
        assert_eq!(r.redact_phone("9840012345"), "[REDACTED_PHONE_01]");
        assert_eq!(r.redact_phone("9840099999"), "[REDACTED_PHONE_02]");
        assert_eq!(r.redact_name("Karthik Subramanian"), "[REDACTED_NAME_01]");
        assert_eq!(
            r.redact_name("  karthik   subramanian "),
            "[REDACTED_NAME_01]"
        );
        assert_eq!(
            r.redact_address("12 Anna Salai, Chennai 600002"),
            "[REDACTED_ADDRESS_01]"
        );

        let scrubbed = r.scrub_free_text(
            "Transferred from 9840012345 PAN ABCDE1234F IP 10.20.30.40 email user@example.com",
        );
        assert!(!scrubbed.contains("9840012345"));
        assert!(!scrubbed.contains("ABCDE1234F"));
        assert!(!scrubbed.contains("10.20.30.40"));
        assert!(!scrubbed.contains("user@example.com"));
        assert!(scrubbed.contains("[REDACTED_PHONE_01]"));
    }
}
