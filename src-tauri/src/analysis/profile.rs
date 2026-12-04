//! Deterministic Suspect Number Profile & Activity Breakdown (FR-8.1, FR-8.2).
//!
//! Computes CDR summary, IPDR count, CAF matches, Top Contacts ranking,
//! unique vs repeat contacts, busiest days, first/last call per day, IST
//! time-window filtering (e.g. 02:00–04:00 IST), linked bank transactions,
//! relevant pattern indicators, and cross-case matches — with real
//! `SourceCitation` entries on every finding.

use crate::analysis::correlation::find_cross_case_links_for_values;
use crate::analysis::patterns::detect_case_patterns;
use crate::analysis::records_query::format_citation_id;
use crate::contracts::{
    BankTransactionRecord, CafRecord, CdrRecord, EvidenceRecordType, SourceCitation,
    SuspectNumberProfile, TopContactStat,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::normalizers::{ist_offset, normalize_phone_str};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyCallActivity {
    pub date_ist: String,
    pub call_count: i64,
    pub total_duration_seconds: i64,
    pub first_call_at: DateTime<Utc>,
    pub last_call_at: DateTime<Utc>,
    pub citations: Vec<SourceCitation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuspectActivityBreakdown {
    pub phone_number: String,
    pub busiest_days: Vec<DailyCallActivity>,
    pub daily_first_last: Vec<DailyCallActivity>,
    pub time_window_ist: Option<String>,
    pub time_window_calls: Vec<CdrRecord>,
    pub time_window_citations: Vec<SourceCitation>,
}

struct CdrWithProvenance {
    rec: CdrRecord,
    sha256_hash: String,
}

impl CdrWithProvenance {
    fn to_citation(&self, crime_number: &str) -> SourceCitation {
        SourceCitation {
            citation_id: format_citation_id("cdr_records", self.rec.id),
            case_id: self.rec.case_id,
            crime_number: crime_number.to_string(),
            evidence_file_id: self.rec.evidence_file_id,
            file_name: self.rec.file_name.clone(),
            sha256_hash: self.sha256_hash.clone(),
            record_type: EvidenceRecordType::Cdr,
            record_table: "cdr_records".to_string(),
            record_id: self.rec.id,
            location: format!("Row {}", self.rec.source_row_number),
            snippet: format!(
                "{} -> {} [{}, {}s] at {}",
                self.rec.calling_number,
                self.rec.called_number,
                self.rec.call_type,
                self.rec.duration_seconds,
                self.rec
                    .call_timestamp
                    .with_timezone(&ist_offset())
                    .format("%d-%m-%Y %H:%M:%S IST")
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }
}

/// Build the complete deterministic `SuspectNumberProfile` for `phone_number` in `case_id`.
pub async fn build_suspect_profile(
    pool: &PgPool,
    case_id: Uuid,
    owner_user_id: Uuid,
    phone_number: &str,
) -> AppResult<SuspectNumberProfile> {
    let norm_phone =
        normalize_phone_str(phone_number).unwrap_or_else(|| phone_number.trim().to_string());
    if norm_phone.is_empty() {
        return Err(AppError::validation(
            "phoneNumber",
            "Phone number must not be empty",
        ));
    }

    let crime_number: String = sqlx::query_scalar("SELECT crime_number FROM cases WHERE id = $1")
        .bind(case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, format!("Case {case_id} not found")))?;

    let cdrs = fetch_suspect_cdrs(pool, case_id, &norm_phone).await?;

    let total_cdr_count = cdrs.len() as i64;
    let total_duration_seconds: i64 = cdrs.iter().map(|c| c.rec.duration_seconds as i64).sum();

    let mut suspect_imeis: HashSet<String> = HashSet::new();
    let mut suspect_cdr_ids: HashSet<i64> = HashSet::new();
    let mut contact_map: HashMap<String, ContactAccum> = HashMap::new();

    for c in &cdrs {
        suspect_cdr_ids.insert(c.rec.id);
        if c.rec.calling_number == norm_phone {
            if let Some(ref imei) = c.rec.imei {
                suspect_imeis.insert(imei.clone());
            }
        }
        let is_outgoing = c.rec.calling_number == norm_phone;
        let peer = if is_outgoing {
            c.rec.called_number.clone()
        } else {
            c.rec.calling_number.clone()
        };

        let entry = contact_map.entry(peer).or_insert_with(|| ContactAccum {
            total_calls: 0,
            incoming_calls: 0,
            outgoing_calls: 0,
            total_duration_seconds: 0,
            first_contact_at: c.rec.call_timestamp,
            last_contact_at: c.rec.call_timestamp,
            citations: Vec::new(),
        });
        entry.total_calls += 1;
        if is_outgoing {
            entry.outgoing_calls += 1;
        } else {
            entry.incoming_calls += 1;
        }
        entry.total_duration_seconds += c.rec.duration_seconds as i64;
        if c.rec.call_timestamp < entry.first_contact_at {
            entry.first_contact_at = c.rec.call_timestamp;
        }
        if c.rec.call_timestamp > entry.last_contact_at {
            entry.last_contact_at = c.rec.call_timestamp;
        }
        if entry.citations.len() < 10 {
            entry.citations.push(c.to_citation(&crime_number));
        }
    }

    let unique_contacts = contact_map.len() as i64;
    let repeat_contacts = contact_map.values().filter(|a| a.total_calls >= 2).count() as i64;

    let mut top_contacts: Vec<TopContactStat> = contact_map
        .into_iter()
        .map(|(peer, acc)| TopContactStat {
            phone_number: peer,
            total_calls: acc.total_calls,
            incoming_calls: acc.incoming_calls,
            outgoing_calls: acc.outgoing_calls,
            total_duration_seconds: acc.total_duration_seconds,
            first_contact_at: acc.first_contact_at,
            last_contact_at: acc.last_contact_at,
            citations: acc.citations,
        })
        .collect();
    top_contacts.sort_by(|a, b| {
        b.total_calls
            .cmp(&a.total_calls)
            .then_with(|| b.total_duration_seconds.cmp(&a.total_duration_seconds))
            .then_with(|| a.phone_number.cmp(&b.phone_number))
    });
    top_contacts.truncate(25);

    // Fetch CAF records matching suspect phone number or IMEIs
    let imei_vec: Vec<String> = suspect_imeis.iter().cloned().collect();
    let caf_rows = sqlx::query(
        r#"
        SELECT
            f.id, f.case_id, f.evidence_file_id, ef.file_name, f.source_row_or_page,
            f.phone_number, f.subscriber_name, f.father_or_spouse_name,
            f.date_of_birth, f.address, f.id_type, f.id_number,
            f.sim_iccid, f.imei_at_activation, f.activation_date,
            f.operator, f.circle
        FROM caf_records f
        JOIN evidence_files ef ON ef.id = f.evidence_file_id
        WHERE f.case_id = $1
          AND (f.phone_number = $2 OR f.imei_at_activation = ANY($3))
        ORDER BY f.id ASC
        "#,
    )
    .bind(case_id)
    .bind(&norm_phone)
    .bind(&imei_vec)
    .fetch_all(pool)
    .await?;

    let mut caf_records = Vec::with_capacity(caf_rows.len());
    let mut subscriber_names: Vec<String> = Vec::new();
    for r in caf_rows {
        let imei_act: Option<String> = r.try_get("imei_at_activation")?;
        if let Some(ref im) = imei_act {
            suspect_imeis.insert(im.clone());
        }
        let sub_name: Option<String> = r.try_get("subscriber_name")?;
        if let Some(ref n) = sub_name {
            if n.trim().len() >= 3 {
                subscriber_names.push(n.trim().to_ascii_lowercase());
            }
        }
        caf_records.push(CafRecord {
            id: r.try_get("id")?,
            case_id: r.try_get("case_id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            source_row_or_page: r.try_get("source_row_or_page")?,
            phone_number: r.try_get("phone_number")?,
            subscriber_name: sub_name,
            father_or_spouse_name: r.try_get("father_or_spouse_name")?,
            date_of_birth: r.try_get("date_of_birth")?,
            address: r.try_get("address")?,
            id_type: r.try_get("id_type")?,
            id_number: r.try_get("id_number")?,
            sim_iccid: r.try_get("sim_iccid")?,
            imei_at_activation: imei_act,
            activation_date: r.try_get("activation_date")?,
            operator: r.try_get("operator")?,
            circle: r.try_get("circle")?,
        });
    }

    // Fetch IPDR count & IPDR IDs + IPs linked to suspect phone or IMEIs
    let imei_vec_all: Vec<String> = suspect_imeis.iter().cloned().collect();
    let ipdr_rows = sqlx::query(
        r#"
        SELECT id, source_ip, public_ip
        FROM ipdr_records
        WHERE case_id = $1 AND is_duplicate = FALSE
          AND (subscriber_number = $2 OR imei = ANY($3))
        "#,
    )
    .bind(case_id)
    .bind(&norm_phone)
    .bind(&imei_vec_all)
    .fetch_all(pool)
    .await?;

    let total_ipdr_count = ipdr_rows.len() as i64;
    let mut suspect_ipdr_ids: HashSet<i64> = HashSet::new();
    let mut suspect_ips: HashSet<String> = HashSet::new();
    for r in ipdr_rows {
        let id: i64 = r.try_get("id")?;
        let src_ip: String = r.try_get("source_ip")?;
        let pub_ip: Option<String> = r.try_get("public_ip")?;
        suspect_ipdr_ids.insert(id);
        suspect_ips.insert(src_ip);
        if let Some(p) = pub_ip {
            suspect_ips.insert(p);
        }
    }

    // Fetch linked bank transactions (mentioning phone / subscriber name, OR within ±30m of suspect calls)
    let all_banks = sqlx::query(
        r#"
        SELECT
            b.id, b.case_id, b.evidence_file_id, ef.file_name, b.source_row_or_page,
            b.account_number, b.bank_name, b.txn_date, b.narration,
            b.debit_amount::float8 AS debit_amount,
            b.credit_amount::float8 AS credit_amount,
            b.balance_amount::float8 AS balance_amount,
            b.mode, b.counterparty, b.reference_number, b.is_duplicate
        FROM bank_transactions b
        JOIN evidence_files ef ON ef.id = b.evidence_file_id
        WHERE b.case_id = $1 AND b.is_duplicate = FALSE
        ORDER BY b.txn_date DESC, b.id DESC
        "#,
    )
    .bind(case_id)
    .fetch_all(pool)
    .await?;

    let window = Duration::minutes(30);
    let mut linked_bank_transactions: Vec<BankTransactionRecord> = Vec::new();
    let mut linked_bank_ids: HashSet<i64> = HashSet::new();
    let mut linked_accounts: HashSet<String> = HashSet::new();

    for r in all_banks {
        let rec = BankTransactionRecord {
            id: r.try_get("id")?,
            case_id: r.try_get("case_id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            source_row_or_page: r.try_get("source_row_or_page")?,
            account_number: r.try_get("account_number")?,
            bank_name: r.try_get("bank_name")?,
            txn_date: r.try_get("txn_date")?,
            narration: r.try_get("narration")?,
            debit_amount: r.try_get("debit_amount")?,
            credit_amount: r.try_get("credit_amount")?,
            balance_amount: r.try_get("balance_amount")?,
            mode: r.try_get("mode")?,
            counterparty: r.try_get("counterparty")?,
            reference_number: r.try_get("reference_number")?,
            is_duplicate: r.try_get("is_duplicate")?,
        };

        let narr_lower = rec.narration.to_ascii_lowercase();
        let cp_lower = rec
            .counterparty
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();

        let direct_mention = narr_lower.contains(&norm_phone)
            || cp_lower.contains(&norm_phone)
            || subscriber_names
                .iter()
                .any(|n| narr_lower.contains(n) || cp_lower.contains(n));

        let temporal_link = !direct_mention
            && cdrs
                .iter()
                .any(|c| (c.rec.call_timestamp - rec.txn_date).abs() <= window);

        if direct_mention || temporal_link {
            linked_bank_ids.insert(rec.id);
            if let Some(ref acct) = rec.account_number {
                linked_accounts.insert(acct.clone());
            }
            linked_bank_transactions.push(rec);
        }
    }

    // Filter case-level pattern indicators relevant to this suspect
    let all_patterns = detect_case_patterns(pool, case_id, Some(30)).await?;
    let indicators = all_patterns
        .into_iter()
        .filter(|pat| {
            pat.description.contains(&norm_phone)
                || pat
                    .citations
                    .iter()
                    .any(|cit| match cit.record_table.as_str() {
                        "cdr_records" => suspect_cdr_ids.contains(&cit.record_id),
                        "ipdr_records" => suspect_ipdr_ids.contains(&cit.record_id),
                        "bank_transactions" => linked_bank_ids.contains(&cit.record_id),
                        _ => false,
                    })
        })
        .collect();

    // Cross-case links for this suspect's phone, IMEIs, IPs, and linked bank accounts
    let mut target_indicators: Vec<String> = vec![norm_phone.clone()];
    target_indicators.extend(suspect_imeis.into_iter());
    target_indicators.extend(suspect_ips.into_iter());
    target_indicators.extend(linked_accounts.into_iter());

    let cross_case_matches =
        find_cross_case_links_for_values(pool, owner_user_id, case_id, &target_indicators).await?;

    Ok(SuspectNumberProfile {
        phone_number: norm_phone,
        total_cdr_count,
        total_ipdr_count,
        total_duration_seconds,
        unique_contacts,
        repeat_contacts,
        caf_records,
        top_contacts,
        linked_bank_transactions,
        indicators,
        cross_case_matches,
    })
}

/// Deterministic Top Contacts ranking helper (directly usable by LLM `get_top_contacts` tool).
pub async fn get_top_contacts(
    pool: &PgPool,
    case_id: Uuid,
    phone_number: &str,
    limit: usize,
) -> AppResult<Vec<TopContactStat>> {
    let norm_phone =
        normalize_phone_str(phone_number).unwrap_or_else(|| phone_number.trim().to_string());
    let crime_number: String = sqlx::query_scalar("SELECT crime_number FROM cases WHERE id = $1")
        .bind(case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, format!("Case {case_id} not found")))?;

    let cdrs = fetch_suspect_cdrs(pool, case_id, &norm_phone).await?;
    let mut contact_map: HashMap<String, ContactAccum> = HashMap::new();

    for c in &cdrs {
        let is_outgoing = c.rec.calling_number == norm_phone;
        let peer = if is_outgoing {
            c.rec.called_number.clone()
        } else {
            c.rec.calling_number.clone()
        };
        let entry = contact_map.entry(peer).or_insert_with(|| ContactAccum {
            total_calls: 0,
            incoming_calls: 0,
            outgoing_calls: 0,
            total_duration_seconds: 0,
            first_contact_at: c.rec.call_timestamp,
            last_contact_at: c.rec.call_timestamp,
            citations: Vec::new(),
        });
        entry.total_calls += 1;
        if is_outgoing {
            entry.outgoing_calls += 1;
        } else {
            entry.incoming_calls += 1;
        }
        entry.total_duration_seconds += c.rec.duration_seconds as i64;
        if c.rec.call_timestamp < entry.first_contact_at {
            entry.first_contact_at = c.rec.call_timestamp;
        }
        if c.rec.call_timestamp > entry.last_contact_at {
            entry.last_contact_at = c.rec.call_timestamp;
        }
        if entry.citations.len() < 10 {
            entry.citations.push(c.to_citation(&crime_number));
        }
    }

    let mut stats: Vec<TopContactStat> = contact_map
        .into_iter()
        .map(|(peer, acc)| TopContactStat {
            phone_number: peer,
            total_calls: acc.total_calls,
            incoming_calls: acc.incoming_calls,
            outgoing_calls: acc.outgoing_calls,
            total_duration_seconds: acc.total_duration_seconds,
            first_contact_at: acc.first_contact_at,
            last_contact_at: acc.last_contact_at,
            citations: acc.citations,
        })
        .collect();
    stats.sort_by(|a, b| {
        b.total_calls
            .cmp(&a.total_calls)
            .then_with(|| b.total_duration_seconds.cmp(&a.total_duration_seconds))
            .then_with(|| a.phone_number.cmp(&b.phone_number))
    });
    stats.truncate(limit.clamp(1, 100));
    Ok(stats)
}

/// Deterministic busiest-days, first/last call per day, and IST time-window breakdown (FR-8.1, FR-8.2).
/// Pass `ist_hour_window: Some((2, 4))` to filter calls occurring between 02:00 and 04:00 IST.
pub async fn build_suspect_activity_breakdown(
    pool: &PgPool,
    case_id: Uuid,
    phone_number: &str,
    ist_hour_window: Option<(u32, u32)>,
) -> AppResult<SuspectActivityBreakdown> {
    let norm_phone =
        normalize_phone_str(phone_number).unwrap_or_else(|| phone_number.trim().to_string());
    let crime_number: String = sqlx::query_scalar("SELECT crime_number FROM cases WHERE id = $1")
        .bind(case_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, format!("Case {case_id} not found")))?;

    let cdrs = fetch_suspect_cdrs(pool, case_id, &norm_phone).await?;
    let ist = ist_offset();

    let mut by_day: BTreeMap<NaiveDate, Vec<&CdrWithProvenance>> = BTreeMap::new();
    let mut time_window_calls = Vec::new();
    let mut time_window_citations = Vec::new();

    for c in &cdrs {
        let local = c.rec.call_timestamp.with_timezone(&ist);
        by_day.entry(local.date_naive()).or_default().push(c);

        if let Some((start_h, end_h)) = ist_hour_window {
            let h = local.hour();
            let in_win = if start_h < end_h {
                h >= start_h && h < end_h
            } else {
                h >= start_h || h < end_h
            };
            if in_win {
                time_window_calls.push(c.rec.clone());
                time_window_citations.push(c.to_citation(&crime_number));
            }
        }
    }

    let mut daily_first_last: Vec<DailyCallActivity> = Vec::with_capacity(by_day.len());
    for (day, rows) in by_day {
        let first_call = rows.iter().min_by_key(|c| c.rec.call_timestamp).unwrap();
        let last_call = rows.iter().max_by_key(|c| c.rec.call_timestamp).unwrap();
        let total_dur: i64 = rows.iter().map(|c| c.rec.duration_seconds as i64).sum();
        let mut citations = vec![first_call.to_citation(&crime_number)];
        if last_call.rec.id != first_call.rec.id {
            citations.push(last_call.to_citation(&crime_number));
        }

        daily_first_last.push(DailyCallActivity {
            date_ist: day.format("%Y-%m-%d").to_string(),
            call_count: rows.len() as i64,
            total_duration_seconds: total_dur,
            first_call_at: first_call.rec.call_timestamp,
            last_call_at: last_call.rec.call_timestamp,
            citations,
        });
    }

    let mut busiest_days = daily_first_last.clone();
    busiest_days.sort_by(|a, b| {
        b.call_count
            .cmp(&a.call_count)
            .then_with(|| b.total_duration_seconds.cmp(&a.total_duration_seconds))
            .then_with(|| a.date_ist.cmp(&b.date_ist))
    });

    let time_window_ist = ist_hour_window.map(|(s, e)| format!("{s:02}:00–{e:02}:00 IST"));

    Ok(SuspectActivityBreakdown {
        phone_number: norm_phone,
        busiest_days,
        daily_first_last,
        time_window_ist,
        time_window_calls,
        time_window_citations,
    })
}

struct ContactAccum {
    total_calls: i64,
    incoming_calls: i64,
    outgoing_calls: i64,
    total_duration_seconds: i64,
    first_contact_at: DateTime<Utc>,
    last_contact_at: DateTime<Utc>,
    citations: Vec<SourceCitation>,
}

async fn fetch_suspect_cdrs(
    pool: &PgPool,
    case_id: Uuid,
    norm_phone: &str,
) -> AppResult<Vec<CdrWithProvenance>> {
    let rows = sqlx::query(
        r#"
        SELECT
            c.id, c.case_id, c.evidence_file_id, ef.file_name, ef.sha256_hash,
            c.source_row_number, c.calling_number, c.called_number, c.call_timestamp,
            c.duration_seconds, c.call_type, c.imei, c.imsi, c.cell_id,
            c.tower_location, c.operator, c.raw_calling_number, c.raw_called_number, c.is_duplicate
        FROM cdr_records c
        JOIN evidence_files ef ON ef.id = c.evidence_file_id
        WHERE c.case_id = $1 AND c.is_duplicate = FALSE
          AND (c.calling_number = $2 OR c.called_number = $2)
        ORDER BY c.call_timestamp ASC, c.id ASC
        "#,
    )
    .bind(case_id)
    .bind(norm_phone)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(CdrWithProvenance {
            rec: CdrRecord {
                id: r.try_get("id")?,
                case_id: r.try_get("case_id")?,
                evidence_file_id: r.try_get("evidence_file_id")?,
                file_name: r.try_get("file_name")?,
                source_row_number: r.try_get("source_row_number")?,
                calling_number: r.try_get("calling_number")?,
                called_number: r.try_get("called_number")?,
                call_timestamp: r.try_get("call_timestamp")?,
                duration_seconds: r.try_get("duration_seconds")?,
                call_type: r.try_get("call_type")?,
                imei: r.try_get("imei")?,
                imsi: r.try_get("imsi")?,
                cell_id: r.try_get("cell_id")?,
                tower_location: r.try_get("tower_location")?,
                operator: r.try_get("operator")?,
                raw_calling_number: r.try_get("raw_calling_number")?,
                raw_called_number: r.try_get("raw_called_number")?,
                is_duplicate: r.try_get("is_duplicate")?,
            },
            sha256_hash: r.try_get("sha256_hash")?,
        });
    }
    Ok(out)
}
