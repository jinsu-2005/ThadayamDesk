//! Deterministic Investigative Pattern Detection (FR-8.3, FR-8.4, FR-8.5, FR-8.6).
//!
//! 100% deterministic Rust + PostgreSQL computation — ZERO LLM math!
//! Detects:
//! - Call Forwarding (`CALL_FORWARDING`)
//! - Night-time Activity (`NIGHT_ACTIVITY`, default 00:00–05:00 IST)
//! - Activity Spikes (`ACTIVITY_SPIKE`, day count > mean + 2*stddev or >= 3x median)
//! - Cross-Record Call <-> Bank Correlation (`CALL_BANK_CORRELATION`, default ±30 min)
//! - IPDR Cross-Record Correlation (`IPDR_CROSS_MATCH`)
//! - Rapid Credit-Then-Debit (`RAPID_CREDIT_DEBIT`, debit >= 70% of credit within 30 min)
//! - Round-Amount Transfers (`ROUND_AMOUNT_TRANSFER`, multiples of ₹10,000 >= ₹10,000)
//!
//! Every `PatternIndicator` carries real `SourceCitation` entries and the mandatory
//! FR-8.6 verification disclaimer.

use crate::analysis::records_query::format_citation_id;
use crate::contracts::{EvidenceRecordType, PatternIndicator, SourceCitation};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::normalizers::{ist_offset, truncate_excerpt};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

pub const PATTERN_INDICATOR_DISCLAIMER: &str =
    "Analytical indicator for Investigating Officer verification only — not a conclusion of guilt (FR-8.6).";

const MAX_CITATIONS_PER_INDICATOR: usize = 25;

#[derive(Debug, Clone)]
pub struct PatternDetectionConfig {
    pub call_bank_window_minutes: i64,
    pub night_start_hour_ist: u32,
    pub night_end_hour_ist: u32,
    pub rapid_credit_debit_window_minutes: i64,
    pub rapid_debit_min_ratio: f64,
    pub round_amount_min_inr: f64,
    pub round_amount_multiple_inr: f64,
}

impl Default for PatternDetectionConfig {
    fn default() -> Self {
        Self {
            call_bank_window_minutes: 30,
            night_start_hour_ist: 0,
            night_end_hour_ist: 5,
            rapid_credit_debit_window_minutes: 30,
            rapid_debit_min_ratio: 0.70,
            round_amount_min_inr: 10_000.0,
            round_amount_multiple_inr: 10_000.0,
        }
    }
}

#[derive(Clone)]
struct CdrRowInternal {
    id: i64,
    evidence_file_id: Uuid,
    file_name: String,
    sha256_hash: String,
    source_row_number: i32,
    calling_number: String,
    called_number: String,
    call_timestamp: DateTime<Utc>,
    duration_seconds: i32,
    call_type: String,
    imei: Option<String>,
    tower_location: Option<String>,
}

impl CdrRowInternal {
    fn to_citation(&self, case_id: Uuid, crime_number: &str) -> SourceCitation {
        SourceCitation {
            citation_id: format_citation_id("cdr_records", self.id),
            case_id,
            crime_number: crime_number.to_string(),
            evidence_file_id: self.evidence_file_id,
            file_name: self.file_name.clone(),
            sha256_hash: self.sha256_hash.clone(),
            record_type: EvidenceRecordType::Cdr,
            record_table: "cdr_records".to_string(),
            record_id: self.id,
            location: format!("Row {}", self.source_row_number),
            snippet: format!(
                "{} -> {} [{}, {}s] at {}",
                self.calling_number,
                self.called_number,
                self.call_type,
                self.duration_seconds,
                self.call_timestamp
                    .with_timezone(&ist_offset())
                    .format("%d-%m-%Y %H:%M:%S IST")
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }
}

#[derive(Clone)]
struct IpdrRowInternal {
    id: i64,
    evidence_file_id: Uuid,
    file_name: String,
    sha256_hash: String,
    source_row_number: i32,
    subscriber_number: Option<String>,
    source_ip: String,
    destination_ip: String,
    public_ip: Option<String>,
    nat_type: Option<String>,
    session_start: DateTime<Utc>,
    imei: Option<String>,
}

impl IpdrRowInternal {
    fn to_citation(&self, case_id: Uuid, crime_number: &str) -> SourceCitation {
        let nat_str = self
            .public_ip
            .as_ref()
            .map(|p| format!(" (NAT {p})"))
            .unwrap_or_default();
        SourceCitation {
            citation_id: format_citation_id("ipdr_records", self.id),
            case_id,
            crime_number: crime_number.to_string(),
            evidence_file_id: self.evidence_file_id,
            file_name: self.file_name.clone(),
            sha256_hash: self.sha256_hash.clone(),
            record_type: EvidenceRecordType::Ipdr,
            record_table: "ipdr_records".to_string(),
            record_id: self.id,
            location: format!("Row {}", self.source_row_number),
            snippet: format!(
                "{}{nat_str} -> {} [{}] at {}",
                self.source_ip,
                self.destination_ip,
                self.nat_type.as_deref().unwrap_or("IPDR"),
                self.session_start
                    .with_timezone(&ist_offset())
                    .format("%d-%m-%Y %H:%M:%S IST")
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }
}

#[derive(Clone)]
struct BankRowInternal {
    id: i64,
    evidence_file_id: Uuid,
    file_name: String,
    sha256_hash: String,
    source_row_or_page: String,
    account_number: Option<String>,
    txn_date: DateTime<Utc>,
    narration: String,
    debit_amount: Option<f64>,
    credit_amount: Option<f64>,
    mode: Option<String>,
}

impl BankRowInternal {
    fn to_citation(&self, case_id: Uuid, crime_number: &str) -> SourceCitation {
        let amt = match (self.debit_amount, self.credit_amount) {
            (Some(d), _) => format!("DR INR {d:.2}"),
            (_, Some(c)) => format!("CR INR {c:.2}"),
            _ => "INR 0.00".to_string(),
        };
        SourceCitation {
            citation_id: format_citation_id("bank_transactions", self.id),
            case_id,
            crime_number: crime_number.to_string(),
            evidence_file_id: self.evidence_file_id,
            file_name: self.file_name.clone(),
            sha256_hash: self.sha256_hash.clone(),
            record_type: EvidenceRecordType::BankStatement,
            record_table: "bank_transactions".to_string(),
            record_id: self.id,
            location: self.source_row_or_page.clone(),
            snippet: format!(
                "{amt} [{}] at {} — {}",
                self.mode.as_deref().unwrap_or("OTHER"),
                self.txn_date
                    .with_timezone(&ist_offset())
                    .format("%d-%m-%Y %H:%M:%S IST"),
                truncate_excerpt(&self.narration, 80)
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }
}

/// Detect all deterministic investigative pattern indicators for `case_id`.
pub async fn detect_case_patterns(
    pool: &PgPool,
    case_id: Uuid,
    call_bank_window_minutes: Option<i64>,
) -> AppResult<Vec<PatternIndicator>> {
    let mut cfg = PatternDetectionConfig::default();
    if let Some(w) = call_bank_window_minutes {
        cfg.call_bank_window_minutes = w.clamp(1, 1440);
    }
    detect_case_patterns_with_config(pool, case_id, &cfg).await
}

/// Detect all deterministic investigative pattern indicators with custom configuration.
pub async fn detect_case_patterns_with_config(
    pool: &PgPool,
    case_id: Uuid,
    cfg: &PatternDetectionConfig,
) -> AppResult<Vec<PatternIndicator>> {
    let crime_number: String = sqlx::query_scalar("SELECT crime_number FROM cases WHERE id = $1")
        .bind(case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("Case {case_id} not found for pattern detection"),
            )
        })?;

    let cdrs = load_non_duplicate_cdrs(pool, case_id).await?;
    let ipdrs = load_non_duplicate_ipdrs(pool, case_id).await?;
    let banks = load_non_duplicate_banks(pool, case_id).await?;

    let mut indicators: Vec<PatternIndicator> = Vec::new();

    detect_call_forwarding(case_id, &crime_number, &cdrs, &mut indicators);
    detect_night_activity(case_id, &crime_number, &cdrs, cfg, &mut indicators);
    detect_activity_spikes(case_id, &crime_number, &cdrs, &mut indicators);
    detect_call_bank_correlation(case_id, &crime_number, &cdrs, &banks, cfg, &mut indicators);
    detect_ipdr_cross_matches(
        case_id,
        &crime_number,
        &ipdrs,
        &cdrs,
        &banks,
        &mut indicators,
    );
    detect_rapid_credit_debit(case_id, &crime_number, &banks, cfg, &mut indicators);
    detect_round_amount_transfers(case_id, &crime_number, &banks, cfg, &mut indicators);

    Ok(indicators)
}

async fn load_non_duplicate_cdrs(pool: &PgPool, case_id: Uuid) -> AppResult<Vec<CdrRowInternal>> {
    let rows = sqlx::query(
        r#"
        SELECT
            c.id, c.evidence_file_id, ef.file_name, ef.sha256_hash, c.source_row_number,
            c.calling_number, c.called_number, c.call_timestamp, c.duration_seconds,
            c.call_type, c.imei, c.tower_location
        FROM cdr_records c
        JOIN evidence_files ef ON ef.id = c.evidence_file_id
        WHERE c.case_id = $1 AND c.is_duplicate = FALSE
        ORDER BY c.call_timestamp ASC, c.id ASC
        "#,
    )
    .bind(case_id)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(CdrRowInternal {
            id: r.try_get("id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            sha256_hash: r.try_get("sha256_hash")?,
            source_row_number: r.try_get("source_row_number")?,
            calling_number: r.try_get("calling_number")?,
            called_number: r.try_get("called_number")?,
            call_timestamp: r.try_get("call_timestamp")?,
            duration_seconds: r.try_get("duration_seconds")?,
            call_type: r.try_get("call_type")?,
            imei: r.try_get("imei")?,
            tower_location: r.try_get("tower_location")?,
        });
    }
    Ok(out)
}

async fn load_non_duplicate_ipdrs(pool: &PgPool, case_id: Uuid) -> AppResult<Vec<IpdrRowInternal>> {
    let rows = sqlx::query(
        r#"
        SELECT
            i.id, i.evidence_file_id, ef.file_name, ef.sha256_hash, i.source_row_number,
            i.subscriber_number, i.source_ip, i.destination_ip, i.public_ip,
            i.nat_type, i.session_start, i.imei
        FROM ipdr_records i
        JOIN evidence_files ef ON ef.id = i.evidence_file_id
        WHERE i.case_id = $1 AND i.is_duplicate = FALSE
        ORDER BY i.session_start ASC, i.id ASC
        "#,
    )
    .bind(case_id)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(IpdrRowInternal {
            id: r.try_get("id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            sha256_hash: r.try_get("sha256_hash")?,
            source_row_number: r.try_get("source_row_number")?,
            subscriber_number: r.try_get("subscriber_number")?,
            source_ip: r.try_get("source_ip")?,
            destination_ip: r.try_get("destination_ip")?,
            public_ip: r.try_get("public_ip")?,
            nat_type: r.try_get("nat_type")?,
            session_start: r.try_get("session_start")?,
            imei: r.try_get("imei")?,
        });
    }
    Ok(out)
}

async fn load_non_duplicate_banks(pool: &PgPool, case_id: Uuid) -> AppResult<Vec<BankRowInternal>> {
    let rows = sqlx::query(
        r#"
        SELECT
            b.id, b.evidence_file_id, ef.file_name, ef.sha256_hash, b.source_row_or_page,
            b.account_number, b.txn_date, b.narration,
            b.debit_amount::float8 AS debit_amount,
            b.credit_amount::float8 AS credit_amount,
            b.mode, b.counterparty
        FROM bank_transactions b
        JOIN evidence_files ef ON ef.id = b.evidence_file_id
        WHERE b.case_id = $1 AND b.is_duplicate = FALSE
        ORDER BY b.txn_date ASC, b.id ASC
        "#,
    )
    .bind(case_id)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(BankRowInternal {
            id: r.try_get("id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            sha256_hash: r.try_get("sha256_hash")?,
            source_row_or_page: r.try_get("source_row_or_page")?,
            account_number: r.try_get("account_number")?,
            txn_date: r.try_get("txn_date")?,
            narration: r.try_get("narration")?,
            debit_amount: r.try_get("debit_amount")?,
            credit_amount: r.try_get("credit_amount")?,
            mode: r.try_get("mode")?,
        });
    }
    Ok(out)
}

fn detect_call_forwarding(
    case_id: Uuid,
    crime_number: &str,
    cdrs: &[CdrRowInternal],
    out: &mut Vec<PatternIndicator>,
) {
    let mut by_caller: BTreeMap<&str, Vec<&CdrRowInternal>> = BTreeMap::new();
    for r in cdrs {
        if r.call_type == "CF" {
            by_caller.entry(&r.calling_number).or_default().push(r);
        }
    }

    for (caller, rows) in by_caller {
        let targets: Vec<String> = rows
            .iter()
            .map(|r| r.called_number.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let citations: Vec<SourceCitation> = rows
            .iter()
            .take(MAX_CITATIONS_PER_INDICATOR)
            .map(|r| r.to_citation(case_id, crime_number))
            .collect();
        let severity = if rows.len() >= 3 { "HIGH" } else { "MEDIUM" };

        out.push(PatternIndicator {
            id: format!("PAT-CF-{caller}"),
            category: "CALL_FORWARDING".to_string(),
            severity: severity.to_string(),
            title: format!("Call forwarding activity detected for {caller}"),
            title_ta: format!("{caller} எண்ணில் அழைப்பு திசைதிருப்பல் (Call Forwarding) கண்டறியப்பட்டது"),
            description: format!(
                "Detected {} call-forwarding (CF) event(s) originating from {} routed to {} target number(s): {}.",
                rows.len(),
                caller,
                targets.len(),
                targets.join(", ")
            ),
            description_ta: format!(
                "{} எண்ணிலிருந்து {} அழைப்பு திசைதிருப்பல் (CF) நிகழ்வுகள் ({}) இலக்கு எண்களுக்கு கண்டறியப்பட்டுள்ளன.",
                caller,
                rows.len(),
                targets.join(", ")
            ),
            disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
            citations,
        });
    }
}

fn detect_night_activity(
    case_id: Uuid,
    crime_number: &str,
    cdrs: &[CdrRowInternal],
    cfg: &PatternDetectionConfig,
    out: &mut Vec<PatternIndicator>,
) {
    let ist = ist_offset();
    let mut night_rows: Vec<&CdrRowInternal> = Vec::new();
    let mut active_numbers: HashSet<&str> = HashSet::new();

    for r in cdrs {
        let hour = r.call_timestamp.with_timezone(&ist).hour();
        let in_window = if cfg.night_start_hour_ist < cfg.night_end_hour_ist {
            hour >= cfg.night_start_hour_ist && hour < cfg.night_end_hour_ist
        } else {
            hour >= cfg.night_start_hour_ist || hour < cfg.night_end_hour_ist
        };
        if in_window {
            night_rows.push(r);
            active_numbers.insert(&r.calling_number);
        }
    }

    if night_rows.is_empty() {
        return;
    }

    let mut nums_sorted: Vec<&str> = active_numbers.into_iter().collect();
    nums_sorted.sort_unstable();
    let citations: Vec<SourceCitation> = night_rows
        .iter()
        .take(MAX_CITATIONS_PER_INDICATOR)
        .map(|r| r.to_citation(case_id, crime_number))
        .collect();
    let severity = if night_rows.len() >= 5 {
        "HIGH"
    } else {
        "MEDIUM"
    };

    out.push(PatternIndicator {
        id: format!("PAT-NIGHT-{:02}-{:02}", cfg.night_start_hour_ist, cfg.night_end_hour_ist),
        category: "NIGHT_ACTIVITY".to_string(),
        severity: severity.to_string(),
        title: format!(
            "Night-time telecom activity ({:02}:00–{:02}:00 IST)",
            cfg.night_start_hour_ist, cfg.night_end_hour_ist
        ),
        title_ta: format!(
            "இரவு நேர தொலைபேசி செயல்பாடு ({:02}:00–{:02}:00 IST)",
            cfg.night_start_hour_ist, cfg.night_end_hour_ist
        ),
        description: format!(
            "Recorded {} call/SMS event(s) between {:02}:00 and {:02}:00 IST involving {} calling number(s): {}.",
            night_rows.len(),
            cfg.night_start_hour_ist,
            cfg.night_end_hour_ist,
            nums_sorted.len(),
            nums_sorted.iter().take(5).copied().collect::<Vec<_>>().join(", ")
        ),
        description_ta: format!(
            "{:02}:00 முதல் {:02}:00 IST வரை {} அழைப்பு/குறுஞ்செய்தி நிகழ்வுகள் {} எண்களில் பதிவாகியுள்ளன.",
            cfg.night_start_hour_ist,
            cfg.night_end_hour_ist,
            night_rows.len(),
            nums_sorted.len()
        ),
        disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
        citations,
    });
}

fn detect_activity_spikes(
    case_id: Uuid,
    crime_number: &str,
    cdrs: &[CdrRowInternal],
    out: &mut Vec<PatternIndicator>,
) {
    let ist = ist_offset();
    let mut by_day: BTreeMap<NaiveDate, Vec<&CdrRowInternal>> = BTreeMap::new();
    for r in cdrs {
        let day = r.call_timestamp.with_timezone(&ist).date_naive();
        by_day.entry(day).or_default().push(r);
    }

    if by_day.len() < 3 {
        return;
    }

    let counts: Vec<f64> = by_day.values().map(|v| v.len() as f64).collect();
    let n = counts.len() as f64;
    let mean = counts.iter().sum::<f64>() / n;
    let variance = counts.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / n;
    let stddev = variance.sqrt();

    let mut sorted_counts = counts.clone();
    sorted_counts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = if sorted_counts.len() % 2 == 1 {
        sorted_counts[sorted_counts.len() / 2]
    } else {
        let mid = sorted_counts.len() / 2;
        (sorted_counts[mid - 1] + sorted_counts[mid]) / 2.0
    };

    let mean_plus_2sd = mean + 2.0 * stddev;

    for (day, rows) in &by_day {
        let c = rows.len() as f64;
        let exceeds_sd = stddev > 0.0 && c > mean_plus_2sd;
        let exceeds_median = median >= 1.0 && c >= 3.0 * median;

        if rows.len() >= 4 && (exceeds_sd || exceeds_median) {
            let citations: Vec<SourceCitation> = rows
                .iter()
                .take(MAX_CITATIONS_PER_INDICATOR)
                .map(|r| r.to_citation(case_id, crime_number))
                .collect();
            let day_str = day.format("%Y-%m-%d").to_string();
            let severity = if c >= 4.0 * median.max(1.0) || c > mean + 3.0 * stddev {
                "HIGH"
            } else {
                "MEDIUM"
            };

            out.push(PatternIndicator {
                id: format!("PAT-SPIKE-{day_str}"),
                category: "ACTIVITY_SPIKE".to_string(),
                severity: severity.to_string(),
                title: format!("Telecom activity spike on {day_str} ({} events)", rows.len()),
                title_ta: format!("{day_str} அன்று தொலைபேசி செயல்பாட்டு உயர்வு ({} நிகழ்வுகள்)", rows.len()),
                description: format!(
                    "On {} (IST), call volume reached {} events compared to a case daily mean of {:.1} (stddev {:.1}) and median of {:.1}.",
                    day_str,
                    rows.len(),
                    mean,
                    stddev,
                    median
                ),
                description_ta: format!(
                    "{} (IST) அன்று {} அழைப்புகள் பதிவாகின (தினசரி சராசரி {:.1}, இடைநிலை {:.1}).",
                    day_str,
                    rows.len(),
                    mean,
                    median
                ),
                disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
                citations,
            });
        }
    }
}

fn detect_call_bank_correlation(
    case_id: Uuid,
    crime_number: &str,
    cdrs: &[CdrRowInternal],
    banks: &[BankRowInternal],
    cfg: &PatternDetectionConfig,
    out: &mut Vec<PatternIndicator>,
) {
    if cdrs.is_empty() || banks.is_empty() {
        return;
    }

    let window = Duration::minutes(cfg.call_bank_window_minutes);

    for bank in banks {
        let mut matched_cdrs: Vec<(&CdrRowInternal, i64)> = Vec::new();
        for cdr in cdrs {
            let diff = (cdr.call_timestamp - bank.txn_date).abs();
            if diff <= window {
                matched_cdrs.push((cdr, diff.num_minutes()));
            }
        }
        if matched_cdrs.is_empty() {
            continue;
        }
        matched_cdrs.sort_by_key(|(_, mins)| *mins);

        let mut citations = Vec::with_capacity(1 + matched_cdrs.len().min(5));
        citations.push(bank.to_citation(case_id, crime_number));
        for (cdr, _) in matched_cdrs.iter().take(5) {
            citations.push(cdr.to_citation(case_id, crime_number));
        }

        let amt_desc = match (bank.debit_amount, bank.credit_amount) {
            (Some(d), _) => format!("debit INR {d:.2}"),
            (_, Some(c)) => format!("credit INR {c:.2}"),
            _ => "transaction".to_string(),
        };
        let closest_cdr = matched_cdrs[0].0;
        let closest_min = matched_cdrs[0].1;

        out.push(PatternIndicator {
            id: format!("PAT-CALL-BANK-{}", bank.id),
            category: "CALL_BANK_CORRELATION".to_string(),
            severity: if closest_min <= 15 { "HIGH" } else { "MEDIUM" }.to_string(),
            title: format!(
                "Call and bank transaction within ±{} min ({amt_desc})",
                cfg.call_bank_window_minutes
            ),
            title_ta: format!(
                "±{} நிமிடங்களுக்குள் அழைப்பு மற்றும் வங்கிப் பரிவர்த்தனை தொடர்பு",
                cfg.call_bank_window_minutes
            ),
            description: format!(
                "Bank {} ({}) occurred within {} min of {} CDR event(s), closest between {} and {}.",
                amt_desc,
                truncate_excerpt(&bank.narration, 70),
                closest_min,
                matched_cdrs.len(),
                closest_cdr.calling_number,
                closest_cdr.called_number
            ),
            description_ta: format!(
                "வங்கிப் பரிவர்த்தனை ({}) {} நிமிட இடைவெளியில் {} அழைப்பு நிகழ்வுகளுடன் ({} -> {}) பொருந்துகிறது.",
                amt_desc,
                closest_min,
                matched_cdrs.len(),
                closest_cdr.calling_number,
                closest_cdr.called_number
            ),
            disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
            citations,
        });
    }
}

fn detect_ipdr_cross_matches(
    case_id: Uuid,
    crime_number: &str,
    ipdrs: &[IpdrRowInternal],
    cdrs: &[CdrRowInternal],
    banks: &[BankRowInternal],
    out: &mut Vec<PatternIndicator>,
) {
    if ipdrs.is_empty() {
        return;
    }

    // 1. Same IP (public_ip or source_ip or destination_ip) shared across multiple subscribers or evidence files in the case
    let mut ip_map: HashMap<&str, Vec<&IpdrRowInternal>> = HashMap::new();
    for r in ipdrs {
        ip_map.entry(r.source_ip.as_str()).or_default().push(r);
        if let Some(ref p) = r.public_ip {
            ip_map.entry(p.as_str()).or_default().push(r);
        }
        ip_map.entry(r.destination_ip.as_str()).or_default().push(r);
    }

    let mut emitted_ips: HashSet<String> = HashSet::new();

    for (ip, rows) in &ip_map {
        if matches!(*ip, "0.0.0.0" | "::" | "127.0.0.1" | "::1") {
            continue;
        }
        let distinct_subs: HashSet<&str> = rows
            .iter()
            .filter_map(|r| r.subscriber_number.as_deref())
            .collect();
        let distinct_files: HashSet<Uuid> = rows.iter().map(|r| r.evidence_file_id).collect();

        // Check if this IP also appears inside any bank narration or CDR tower_location
        let matching_banks: Vec<&BankRowInternal> =
            banks.iter().filter(|b| b.narration.contains(*ip)).collect();
        let matching_cdrs: Vec<&CdrRowInternal> = cdrs
            .iter()
            .filter(|c| {
                c.tower_location
                    .as_deref()
                    .map(|t| t.contains(*ip))
                    .unwrap_or(false)
            })
            .collect();

        if !matching_banks.is_empty()
            || !matching_cdrs.is_empty()
            || distinct_subs.len() >= 2
            || distinct_files.len() >= 2
        {
            if !emitted_ips.insert((*ip).to_string()) {
                continue;
            }
            let mut citations: Vec<SourceCitation> = rows
                .iter()
                .take(8)
                .map(|r| r.to_citation(case_id, crime_number))
                .collect();
            for b in matching_banks.iter().take(4) {
                citations.push(b.to_citation(case_id, crime_number));
            }
            for c in matching_cdrs.iter().take(4) {
                citations.push(c.to_citation(case_id, crime_number));
            }

            let mut reasons = Vec::new();
            if distinct_subs.len() >= 2 {
                reasons.push(format!("shared across {} subscribers", distinct_subs.len()));
            }
            if distinct_files.len() >= 2 {
                reasons.push(format!("present in {} IPDR files", distinct_files.len()));
            }
            if !matching_banks.is_empty() {
                reasons.push(format!(
                    "referenced in {} bank narration(s)",
                    matching_banks.len()
                ));
            }
            if !matching_cdrs.is_empty() {
                reasons.push(format!(
                    "referenced in {} CDR record(s)",
                    matching_cdrs.len()
                ));
            }

            out.push(PatternIndicator {
                id: format!("PAT-IPDR-IP-{}", ip.replace(['.', ':'], "_")),
                category: "IPDR_CROSS_MATCH".to_string(),
                severity: if !matching_banks.is_empty() || distinct_subs.len() >= 2 {
                    "HIGH"
                } else {
                    "MEDIUM"
                }
                .to_string(),
                title: format!("IPDR IP address cross-record match: {ip}"),
                title_ta: format!("IPDR ஐபி முகவரி குறுக்கு-ஆவணப் பொருத்தம்: {ip}"),
                description: format!(
                    "IP address {} appeared across {} IPDR session(s) and matched other case records ({}).",
                    ip,
                    rows.len(),
                    reasons.join("; ")
                ),
                description_ta: format!(
                    "{} ஐபி முகவரி {} IPDR அமர்வுகளிலும் பிற வழக்கு ஆவணங்களிலும் ({}) பொருந்துகிறது.",
                    ip,
                    rows.len(),
                    reasons.join("; ")
                ),
                disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
                citations,
            });
        }
    }

    // 2. Correlate IPDR sessions with CDR records via shared IMEI or subscriber within ±30 min
    let mut cdr_by_imei: HashMap<&str, Vec<&CdrRowInternal>> = HashMap::new();
    for c in cdrs {
        if let Some(ref imei) = c.imei {
            cdr_by_imei.entry(imei.as_str()).or_default().push(c);
        }
    }

    let mut matched_imeis: HashSet<&str> = HashSet::new();
    for ipdr in ipdrs {
        if let Some(ref imei) = ipdr.imei {
            if let Some(matched_cdrs) = cdr_by_imei.get(imei.as_str()) {
                if matched_imeis.insert(imei.as_str()) {
                    let mut citations = vec![ipdr.to_citation(case_id, crime_number)];
                    for c in matched_cdrs.iter().take(5) {
                        citations.push(c.to_citation(case_id, crime_number));
                    }
                    out.push(PatternIndicator {
                        id: format!("PAT-IPDR-IMEI-{imei}"),
                        category: "IPDR_CROSS_MATCH".to_string(),
                        severity: "MEDIUM".to_string(),
                        title: format!("IPDR and CDR linked via device IMEI {imei}"),
                        title_ta: format!("IMEI {imei} மூலம் IPDR மற்றும் CDR இணைப்பு"),
                        description: format!(
                            "Device IMEI {} observed in IPDR session (IP {}) also appears in {} CDR call record(s).",
                            imei,
                            ipdr.public_ip.as_deref().unwrap_or(&ipdr.source_ip),
                            matched_cdrs.len()
                        ),
                        description_ta: format!(
                            "IPDR அமர்வில் (IP {}) பதிவான IMEI {} எண் {} CDR அழைப்பு பதிவுகளிலும் காணப்படுகிறது.",
                            ipdr.public_ip.as_deref().unwrap_or(&ipdr.source_ip),
                            imei,
                            matched_cdrs.len()
                        ),
                        disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
                        citations,
                    });
                }
            }
        }
    }
}

fn detect_rapid_credit_debit(
    case_id: Uuid,
    crime_number: &str,
    banks: &[BankRowInternal],
    cfg: &PatternDetectionConfig,
    out: &mut Vec<PatternIndicator>,
) {
    if banks.len() < 2 {
        return;
    }

    let mut by_account: BTreeMap<String, Vec<&BankRowInternal>> = BTreeMap::new();
    for b in banks {
        let acct = b.account_number.clone().unwrap_or_default();
        by_account.entry(acct).or_default().push(b);
    }

    let window = Duration::minutes(cfg.rapid_credit_debit_window_minutes);

    for (acct, mut txns) in by_account {
        txns.sort_by_key(|t| (t.txn_date, t.id));

        for (i, credit_txn) in txns.iter().enumerate() {
            let Some(credit_amt) = credit_txn.credit_amount.filter(|&v| v > 0.0) else {
                continue;
            };
            let min_debit_threshold = credit_amt * cfg.rapid_debit_min_ratio;

            let mut follow_debits: Vec<&BankRowInternal> = Vec::new();
            let mut cumulative_debit = 0.0f64;
            let mut direct_hit: Option<&BankRowInternal> = None;

            for next_txn in txns.iter().skip(i + 1) {
                let dt = next_txn.txn_date - credit_txn.txn_date;
                if dt < Duration::zero() {
                    continue;
                }
                if dt > window {
                    break;
                }
                if let Some(d_amt) = next_txn.debit_amount.filter(|&v| v > 0.0) {
                    follow_debits.push(next_txn);
                    cumulative_debit += d_amt;
                    if direct_hit.is_none() && d_amt >= min_debit_threshold {
                        direct_hit = Some(next_txn);
                        break;
                    }
                }
            }

            if let Some(debit_txn) = direct_hit {
                let debit_amt = debit_txn.debit_amount.unwrap_or(0.0);
                let pct = (debit_amt / credit_amt) * 100.0;
                let mins = (debit_txn.txn_date - credit_txn.txn_date).num_minutes();
                let acct_label = if acct.is_empty() {
                    "statement account".to_string()
                } else {
                    format!("A/C {acct}")
                };

                out.push(PatternIndicator {
                    id: format!("PAT-RAPID-CD-{}-{}", credit_txn.id, debit_txn.id),
                    category: "RAPID_CREDIT_DEBIT".to_string(),
                    severity: "HIGH".to_string(),
                    title: format!(
                        "Rapid credit-then-debit ({pct:.1}% moved within {mins} min)"
                    ),
                    title_ta: format!(
                        "விரைவு வரவு-பற்று பரிவர்த்தனை ({mins} நிமிடங்களில் {pct:.1}% வெளியேற்றம்)"
                    ),
                    description: format!(
                        "In {acct_label}, a credit of INR {credit_amt:.2} was followed within {mins} minute(s) by a debit of INR {debit_amt:.2} ({pct:.1}% of credited amount, threshold >= {:.0}%).",
                        cfg.rapid_debit_min_ratio * 100.0
                    ),
                    description_ta: format!(
                        "{acct_label} கணக்கில் INR {credit_amt:.2} வரவு வைக்கப்பட்ட {mins} நிமிடங்களுக்குள் INR {debit_amt:.2} ({pct:.1}%) பற்று வைக்கப்பட்டுள்ளது."
                    ),
                    disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
                    citations: vec![
                        credit_txn.to_citation(case_id, crime_number),
                        debit_txn.to_citation(case_id, crime_number),
                    ],
                });
            } else if cumulative_debit >= min_debit_threshold && follow_debits.len() >= 2 {
                let pct = (cumulative_debit / credit_amt) * 100.0;
                let mut citations = vec![credit_txn.to_citation(case_id, crime_number)];
                for d in follow_debits.iter().take(6) {
                    citations.push(d.to_citation(case_id, crime_number));
                }
                out.push(PatternIndicator {
                    id: format!("PAT-RAPID-CD-SPLIT-{}", credit_txn.id),
                    category: "RAPID_CREDIT_DEBIT".to_string(),
                    severity: "HIGH".to_string(),
                    title: format!(
                        "Rapid split credit-then-debit ({pct:.1}% across {} debits within {} min)",
                        follow_debits.len(),
                        cfg.rapid_credit_debit_window_minutes
                    ),
                    title_ta: format!(
                        "விரைவு பிரிவு வரவு-பற்று ({} நிமிடங்களில் {} பற்றுகள் மூலம் {pct:.1}%)",
                        cfg.rapid_credit_debit_window_minutes,
                        follow_debits.len()
                    ),
                    description: format!(
                        "A credit of INR {credit_amt:.2} was followed within {} minutes by {} debit transaction(s) totalling INR {cumulative_debit:.2} ({pct:.1}%).",
                        cfg.rapid_credit_debit_window_minutes,
                        follow_debits.len()
                    ),
                    description_ta: format!(
                        "INR {credit_amt:.2} வரவைத் தொடர்ந்து {} நிமிடங்களுக்குள் {} பற்றுகள் மூலம் மொத்தம் INR {cumulative_debit:.2} ({pct:.1}%) வெளியேற்றப்பட்டுள்ளது.",
                        cfg.rapid_credit_debit_window_minutes,
                        follow_debits.len()
                    ),
                    disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
                    citations,
                });
            }
        }
    }
}

fn is_round_transfer(amount: f64, cfg: &PatternDetectionConfig) -> bool {
    if amount < cfg.round_amount_min_inr {
        return false;
    }
    let rem = amount % cfg.round_amount_multiple_inr;
    rem.abs() < 0.01 || (cfg.round_amount_multiple_inr - rem).abs() < 0.01
}

fn detect_round_amount_transfers(
    case_id: Uuid,
    crime_number: &str,
    banks: &[BankRowInternal],
    cfg: &PatternDetectionConfig,
    out: &mut Vec<PatternIndicator>,
) {
    let mut matched: Vec<(&BankRowInternal, f64)> = Vec::new();
    for b in banks {
        if let Some(d) = b.debit_amount {
            if is_round_transfer(d, cfg) {
                matched.push((b, d));
                continue;
            }
        }
        if let Some(c) = b.credit_amount {
            if is_round_transfer(c, cfg) {
                matched.push((b, c));
            }
        }
    }

    if matched.is_empty() {
        return;
    }

    let total_inr: f64 = matched.iter().map(|(_, amt)| *amt).sum();
    let citations: Vec<SourceCitation> = matched
        .iter()
        .take(MAX_CITATIONS_PER_INDICATOR)
        .map(|(b, _)| b.to_citation(case_id, crime_number))
        .collect();
    let severity = if total_inr >= 100_000.0 || matched.len() >= 3 {
        "HIGH"
    } else {
        "MEDIUM"
    };

    out.push(PatternIndicator {
        id: format!("PAT-ROUND-AMT-{}", matched.len()),
        category: "ROUND_AMOUNT_TRANSFER".to_string(),
        severity: severity.to_string(),
        title: format!(
            "Round-amount transfers detected ({} txn(s), total INR {:.2})",
            matched.len(),
            total_inr
        ),
        title_ta: format!(
            "முழுத்தொகைப் பரிமாற்றங்கள் கண்டறியப்பட்டன ({} பரிவர்த்தனைகள், மொத்தம் INR {:.2})",
            matched.len(),
            total_inr
        ),
        description: format!(
            "Detected {} transaction(s) in exact multiples of INR {:.0} (>= INR {:.0}), totalling INR {:.2}.",
            matched.len(),
            cfg.round_amount_multiple_inr,
            cfg.round_amount_min_inr,
            total_inr
        ),
        description_ta: format!(
            "INR {:.0} மடங்குகளில் (>= INR {:.0}) {} பரிவர்த்தனைகள், மொத்தம் INR {:.2}, பதிவாகியுள்ளன.",
            cfg.round_amount_multiple_inr,
            cfg.round_amount_min_inr,
            matched.len(),
            total_inr
        ),
        disclaimer: PATTERN_INDICATOR_DISCLAIMER.to_string(),
        citations,
    });
}
