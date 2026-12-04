//! Deterministic, paginated record queries and row-level source provenance
//! inspection (`inspect_source_record`) for IPC commands and LLM tools.

use crate::contracts::{
    BankTransactionRecord, CafRecord, CdrRecord, EvidenceRecordType, IpdrRecord, SourceCitation,
    SourceInspectionPayload,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::normalizers::normalize_phone_str;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagedResult<T> {
    pub rows: Vec<T>,
    pub total: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdrQueryFilter {
    pub phone_filter: Option<String>,
    pub call_type: Option<String>,
    pub night_only: Option<bool>,
    pub ist_start_hour: Option<i32>,
    pub ist_end_hour: Option<i32>,
    pub from_iso: Option<DateTime<Utc>>,
    pub to_iso: Option<DateTime<Utc>>,
    pub include_duplicates: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpdrQueryFilter {
    pub ip_filter: Option<String>,
    pub subscriber_filter: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CafQueryFilter {
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankQueryFilter {
    pub query: Option<String>,
    pub mode: Option<String>,
    pub min_amount: Option<f64>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

fn clamp_limit(limit: Option<i64>) -> i64 {
    limit.unwrap_or(50).clamp(1, 1000)
}

fn clamp_offset(offset: Option<i64>) -> i64 {
    offset.unwrap_or(0).max(0)
}

/// Paginated deterministic query over `cdr_records` strictly scoped to `case_id`.
pub async fn query_cdr(
    pool: &PgPool,
    case_id: Uuid,
    filter: &CdrQueryFilter,
) -> AppResult<PagedResult<CdrRecord>> {
    let limit = clamp_limit(filter.limit);
    let offset = clamp_offset(filter.offset);

    let mut count_qb: QueryBuilder<Postgres> =
        QueryBuilder::new("SELECT COUNT(*)::bigint FROM cdr_records c WHERE c.case_id = ");
    count_qb.push_bind(case_id);
    apply_cdr_filters(&mut count_qb, filter);
    let total: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"
        SELECT
            c.id, c.case_id, c.evidence_file_id, ef.file_name, c.source_row_number,
            c.calling_number, c.called_number, c.call_timestamp, c.duration_seconds,
            c.call_type, c.imei, c.imsi, c.cell_id, c.tower_location, c.operator,
            c.raw_calling_number, c.raw_called_number, c.is_duplicate
        FROM cdr_records c
        JOIN evidence_files ef ON ef.id = c.evidence_file_id
        WHERE c.case_id = 
        "#,
    );
    qb.push_bind(case_id);
    apply_cdr_filters(&mut qb, filter);
    qb.push(" ORDER BY c.call_timestamp DESC, c.id DESC LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let db_rows = qb.build().fetch_all(pool).await?;
    let mut rows = Vec::with_capacity(db_rows.len());
    for r in db_rows {
        rows.push(CdrRecord {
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
        });
    }

    Ok(PagedResult { rows, total })
}

fn apply_cdr_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a CdrQueryFilter) {
    if filter.include_duplicates == Some(false) {
        qb.push(" AND c.is_duplicate = FALSE");
    }
    if let Some(ref phone) = filter.phone_filter {
        let trimmed = phone.trim();
        if !trimmed.is_empty() {
            let norm = normalize_phone_str(trimmed).unwrap_or_else(|| trimmed.to_string());
            let like_pat = format!("%{trimmed}%");
            qb.push(" AND (c.calling_number = ");
            qb.push_bind(norm.clone());
            qb.push(" OR c.called_number = ");
            qb.push_bind(norm.clone());
            qb.push(" OR c.imei = ");
            qb.push_bind(norm);
            qb.push(" OR c.calling_number ILIKE ");
            qb.push_bind(like_pat.clone());
            qb.push(" OR c.called_number ILIKE ");
            qb.push_bind(like_pat);
            qb.push(")");
        }
    }
    if let Some(ref ct) = filter.call_type {
        let upper = ct.trim().to_ascii_uppercase();
        if !upper.is_empty() {
            qb.push(" AND c.call_type = ");
            qb.push_bind(upper);
        }
    }
    if filter.night_only == Some(true) {
        qb.push(" AND EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) >= 0 AND EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) < 5");
    }
    if let (Some(start_h), Some(end_h)) = (filter.ist_start_hour, filter.ist_end_hour) {
        let s = start_h.clamp(0, 23);
        let e = end_h.clamp(0, 24);
        if s < e {
            qb.push(" AND EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) >= ");
            qb.push_bind(s);
            qb.push(" AND EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) < ");
            qb.push_bind(e);
        } else if s > e {
            qb.push(" AND (EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) >= ");
            qb.push_bind(s);
            qb.push(" OR EXTRACT(HOUR FROM (c.call_timestamp AT TIME ZONE 'Asia/Kolkata')) < ");
            qb.push_bind(e);
            qb.push(")");
        }
    }
    if let Some(from) = filter.from_iso {
        qb.push(" AND c.call_timestamp >= ");
        qb.push_bind(from);
    }
    if let Some(to) = filter.to_iso {
        qb.push(" AND c.call_timestamp <= ");
        qb.push_bind(to);
    }
}

/// Paginated deterministic query over `ipdr_records` strictly scoped to `case_id`.
pub async fn query_ipdr(
    pool: &PgPool,
    case_id: Uuid,
    filter: &IpdrQueryFilter,
) -> AppResult<PagedResult<IpdrRecord>> {
    let limit = clamp_limit(filter.limit);
    let offset = clamp_offset(filter.offset);

    let mut count_qb: QueryBuilder<Postgres> =
        QueryBuilder::new("SELECT COUNT(*)::bigint FROM ipdr_records i WHERE i.case_id = ");
    count_qb.push_bind(case_id);
    apply_ipdr_filters(&mut count_qb, filter);
    let total: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"
        SELECT
            i.id, i.case_id, i.evidence_file_id, ef.file_name, i.source_row_number,
            i.subscriber_number, i.source_ip, i.source_port,
            i.destination_ip, i.destination_port, i.public_ip, i.public_port,
            i.nat_type, i.session_start, i.session_end, i.data_volume_bytes,
            i.imei, i.cell_id, i.is_duplicate
        FROM ipdr_records i
        JOIN evidence_files ef ON ef.id = i.evidence_file_id
        WHERE i.case_id = 
        "#,
    );
    qb.push_bind(case_id);
    apply_ipdr_filters(&mut qb, filter);
    qb.push(" ORDER BY i.session_start DESC, i.id DESC LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let db_rows = qb.build().fetch_all(pool).await?;
    let mut rows = Vec::with_capacity(db_rows.len());
    for r in db_rows {
        rows.push(IpdrRecord {
            id: r.try_get("id")?,
            case_id: r.try_get("case_id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            source_row_number: r.try_get("source_row_number")?,
            subscriber_number: r.try_get("subscriber_number")?,
            source_ip: r.try_get("source_ip")?,
            source_port: r.try_get("source_port")?,
            destination_ip: r.try_get("destination_ip")?,
            destination_port: r.try_get("destination_port")?,
            public_ip: r.try_get("public_ip")?,
            public_port: r.try_get("public_port")?,
            nat_type: r.try_get("nat_type")?,
            session_start: r.try_get("session_start")?,
            session_end: r.try_get("session_end")?,
            data_volume_bytes: r.try_get("data_volume_bytes")?,
            imei: r.try_get("imei")?,
            cell_id: r.try_get("cell_id")?,
            is_duplicate: r.try_get("is_duplicate")?,
        });
    }

    Ok(PagedResult { rows, total })
}

fn apply_ipdr_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a IpdrQueryFilter) {
    if let Some(ref ip) = filter.ip_filter {
        let trimmed = ip.trim();
        if !trimmed.is_empty() {
            let pat = format!("%{trimmed}%");
            qb.push(" AND (i.source_ip ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR i.destination_ip ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR i.public_ip ILIKE ");
            qb.push_bind(pat);
            qb.push(")");
        }
    }
    if let Some(ref sub) = filter.subscriber_filter {
        let trimmed = sub.trim();
        if !trimmed.is_empty() {
            let norm = normalize_phone_str(trimmed).unwrap_or_else(|| trimmed.to_string());
            qb.push(" AND (i.subscriber_number = ");
            qb.push_bind(norm.clone());
            qb.push(" OR i.imei = ");
            qb.push_bind(norm);
            qb.push(")");
        }
    }
}

/// Paginated deterministic query over `caf_records` strictly scoped to `case_id`.
pub async fn query_caf(
    pool: &PgPool,
    case_id: Uuid,
    filter: &CafQueryFilter,
) -> AppResult<PagedResult<CafRecord>> {
    let limit = clamp_limit(filter.limit);
    let offset = clamp_offset(filter.offset);

    let mut count_qb: QueryBuilder<Postgres> =
        QueryBuilder::new("SELECT COUNT(*)::bigint FROM caf_records f WHERE f.case_id = ");
    count_qb.push_bind(case_id);
    apply_caf_filters(&mut count_qb, filter);
    let total: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"
        SELECT
            f.id, f.case_id, f.evidence_file_id, ef.file_name, f.source_row_or_page,
            f.phone_number, f.subscriber_name, f.father_or_spouse_name,
            f.date_of_birth, f.address, f.id_type, f.id_number,
            f.sim_iccid, f.imei_at_activation, f.activation_date,
            f.operator, f.circle
        FROM caf_records f
        JOIN evidence_files ef ON ef.id = f.evidence_file_id
        WHERE f.case_id = 
        "#,
    );
    qb.push_bind(case_id);
    apply_caf_filters(&mut qb, filter);
    qb.push(" ORDER BY f.id DESC LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let db_rows = qb.build().fetch_all(pool).await?;
    let mut rows = Vec::with_capacity(db_rows.len());
    for r in db_rows {
        rows.push(CafRecord {
            id: r.try_get("id")?,
            case_id: r.try_get("case_id")?,
            evidence_file_id: r.try_get("evidence_file_id")?,
            file_name: r.try_get("file_name")?,
            source_row_or_page: r.try_get("source_row_or_page")?,
            phone_number: r.try_get("phone_number")?,
            subscriber_name: r.try_get("subscriber_name")?,
            father_or_spouse_name: r.try_get("father_or_spouse_name")?,
            date_of_birth: r.try_get("date_of_birth")?,
            address: r.try_get("address")?,
            id_type: r.try_get("id_type")?,
            id_number: r.try_get("id_number")?,
            sim_iccid: r.try_get("sim_iccid")?,
            imei_at_activation: r.try_get("imei_at_activation")?,
            activation_date: r.try_get("activation_date")?,
            operator: r.try_get("operator")?,
            circle: r.try_get("circle")?,
        });
    }

    Ok(PagedResult { rows, total })
}

fn apply_caf_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a CafQueryFilter) {
    if let Some(ref q) = filter.query {
        let trimmed = q.trim();
        if !trimmed.is_empty() {
            let norm = normalize_phone_str(trimmed).unwrap_or_else(|| trimmed.to_string());
            let pat = format!("%{trimmed}%");
            qb.push(" AND (f.phone_number = ");
            qb.push_bind(norm);
            qb.push(" OR f.phone_number ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR f.subscriber_name ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR f.address ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR f.id_number ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR f.sim_iccid ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR f.imei_at_activation ILIKE ");
            qb.push_bind(pat);
            qb.push(")");
        }
    }
}

/// Paginated deterministic query over `bank_transactions` strictly scoped to `case_id`.
pub async fn query_bank(
    pool: &PgPool,
    case_id: Uuid,
    filter: &BankQueryFilter,
) -> AppResult<PagedResult<BankTransactionRecord>> {
    let limit = clamp_limit(filter.limit);
    let offset = clamp_offset(filter.offset);

    let mut count_qb: QueryBuilder<Postgres> =
        QueryBuilder::new("SELECT COUNT(*)::bigint FROM bank_transactions b WHERE b.case_id = ");
    count_qb.push_bind(case_id);
    apply_bank_filters(&mut count_qb, filter);
    let total: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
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
        WHERE b.case_id = 
        "#,
    );
    qb.push_bind(case_id);
    apply_bank_filters(&mut qb, filter);
    qb.push(" ORDER BY b.txn_date DESC, b.id DESC LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let db_rows = qb.build().fetch_all(pool).await?;
    let mut rows = Vec::with_capacity(db_rows.len());
    for r in db_rows {
        rows.push(BankTransactionRecord {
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
        });
    }

    Ok(PagedResult { rows, total })
}

fn apply_bank_filters<'a>(qb: &mut QueryBuilder<'a, Postgres>, filter: &'a BankQueryFilter) {
    if let Some(ref q) = filter.query {
        let trimmed = q.trim();
        if !trimmed.is_empty() {
            let pat = format!("%{trimmed}%");
            qb.push(" AND (b.narration ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR b.counterparty ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR b.reference_number ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR b.account_number ILIKE ");
            qb.push_bind(pat.clone());
            qb.push(" OR b.bank_name ILIKE ");
            qb.push_bind(pat);
            qb.push(")");
        }
    }
    if let Some(ref mode) = filter.mode {
        let upper = mode.trim().to_ascii_uppercase();
        if !upper.is_empty() {
            qb.push(" AND b.mode = ");
            qb.push_bind(upper);
        }
    }
    if let Some(min_amt) = filter.min_amount {
        qb.push(" AND (COALESCE(b.debit_amount::float8, 0) >= ");
        qb.push_bind(min_amt);
        qb.push(" OR COALESCE(b.credit_amount::float8, 0) >= ");
        qb.push_bind(min_amt);
        qb.push(")");
    }
}

/// Deterministic helper to map a record table name to its `EvidenceRecordType`.
pub fn record_type_for_table(record_table: &str) -> Option<EvidenceRecordType> {
    match record_table {
        "cdr_records" => Some(EvidenceRecordType::Cdr),
        "ipdr_records" => Some(EvidenceRecordType::Ipdr),
        "caf_records" => Some(EvidenceRecordType::Caf),
        "bank_transactions" => Some(EvidenceRecordType::BankStatement),
        _ => None,
    }
}

/// Format a stable, deterministic `citation_id` for a database record.
pub fn format_citation_id(record_table: &str, record_id: i64) -> String {
    let prefix = match record_table {
        "cdr_records" => "CDR",
        "ipdr_records" => "IPDR",
        "caf_records" => "CAF",
        "bank_transactions" => "BANK",
        _ => "REC",
    };
    format!("{prefix}-{record_id}")
}

/// Fetch a compact provenance snippet for any record table/id (used by correlation & inspection).
pub async fn fetch_record_snippet(
    pool: &PgPool,
    record_table: &str,
    record_id: i64,
) -> AppResult<String> {
    match record_table {
        "cdr_records" => {
            let row = sqlx::query(
                r#"
                SELECT calling_number, called_number, call_timestamp, duration_seconds, call_type, imei
                FROM cdr_records WHERE id = $1
                "#,
            )
            .bind(record_id)
            .fetch_optional(pool)
            .await?;
            if let Some(r) = row {
                let calling: String = r.try_get("calling_number")?;
                let called: String = r.try_get("called_number")?;
                let ts: DateTime<Utc> = r.try_get("call_timestamp")?;
                let dur: i32 = r.try_get("duration_seconds")?;
                let ct: String = r.try_get("call_type")?;
                let imei: Option<String> = r.try_get("imei")?;
                let imei_part = imei.map(|v| format!(" IMEI={v}")).unwrap_or_default();
                return Ok(format!(
                    "{calling} -> {called} [{ct}, {dur}s] at {}{imei_part}",
                    ts.to_rfc3339()
                ));
            }
        }
        "ipdr_records" => {
            let row = sqlx::query(
                r#"
                SELECT subscriber_number, source_ip, public_ip, destination_ip, nat_type, session_start
                FROM ipdr_records WHERE id = $1
                "#,
            )
            .bind(record_id)
            .fetch_optional(pool)
            .await?;
            if let Some(r) = row {
                let sub: Option<String> = r.try_get("subscriber_number")?;
                let src: String = r.try_get("source_ip")?;
                let pub_ip: Option<String> = r.try_get("public_ip")?;
                let dst: String = r.try_get("destination_ip")?;
                let nat: Option<String> = r.try_get("nat_type")?;
                let ts: DateTime<Utc> = r.try_get("session_start")?;
                let nat_part = pub_ip.map(|p| format!(" (NAT {p})")).unwrap_or_default();
                let sub_part = sub.map(|s| format!("Sub {s} ")).unwrap_or_default();
                let type_part = nat.unwrap_or_else(|| "IPDR".to_string());
                return Ok(format!(
                    "{sub_part}{src}{nat_part} -> {dst} [{type_part}] at {}",
                    ts.to_rfc3339()
                ));
            }
        }
        "caf_records" => {
            let row = sqlx::query(
                r#"
                SELECT phone_number, subscriber_name, operator, imei_at_activation
                FROM caf_records WHERE id = $1
                "#,
            )
            .bind(record_id)
            .fetch_optional(pool)
            .await?;
            if let Some(r) = row {
                let phone: String = r.try_get("phone_number")?;
                let name: Option<String> = r.try_get("subscriber_name")?;
                let op: Option<String> = r.try_get("operator")?;
                let imei: Option<String> = r.try_get("imei_at_activation")?;
                return Ok(format!(
                    "CAF {phone} ({}, {}, IMEI={})",
                    name.unwrap_or_else(|| "Unknown".to_string()),
                    op.unwrap_or_else(|| "Unknown".to_string()),
                    imei.unwrap_or_else(|| "-".to_string())
                ));
            }
        }
        "bank_transactions" => {
            let row = sqlx::query(
                r#"
                SELECT account_number, txn_date, debit_amount::float8 AS debit_amount,
                       credit_amount::float8 AS credit_amount, mode, narration
                FROM bank_transactions WHERE id = $1
                "#,
            )
            .bind(record_id)
            .fetch_optional(pool)
            .await?;
            if let Some(r) = row {
                let acct: Option<String> = r.try_get("account_number")?;
                let ts: DateTime<Utc> = r.try_get("txn_date")?;
                let debit: Option<f64> = r.try_get("debit_amount")?;
                let credit: Option<f64> = r.try_get("credit_amount")?;
                let mode: Option<String> = r.try_get("mode")?;
                let narr: String = r.try_get("narration")?;
                let amt_str = match (debit, credit) {
                    (Some(d), _) => format!("DR INR {d:.2}"),
                    (_, Some(c)) => format!("CR INR {c:.2}"),
                    _ => "INR 0.00".to_string(),
                };
                let acct_str = acct.map(|a| format!("A/C {a} ")).unwrap_or_default();
                return Ok(format!(
                    "{acct_str}{amt_str} [{}] at {} — {}",
                    mode.unwrap_or_else(|| "OTHER".to_string()),
                    ts.to_rfc3339(),
                    crate::parsers::normalizers::truncate_excerpt(&narr, 90)
                ));
            }
        }
        _ => {}
    }

    Ok(format!("{record_table}#{record_id}"))
}

/// Inspect exact row/page-level provenance for a cited record strictly inside `case_id`.
pub async fn inspect_source_record(
    pool: &PgPool,
    case_id: Uuid,
    record_table: &str,
    record_id: i64,
) -> AppResult<SourceInspectionPayload> {
    let record_type = record_type_for_table(record_table).ok_or_else(|| {
        AppError::validation(
            "recordTable",
            format!("Unsupported record table '{record_table}' for source inspection"),
        )
    })?;

    match record_table {
        "cdr_records" => inspect_cdr_row(pool, case_id, record_id, record_type).await,
        "ipdr_records" => inspect_ipdr_row(pool, case_id, record_id, record_type).await,
        "caf_records" => inspect_caf_row(pool, case_id, record_id, record_type).await,
        "bank_transactions" => inspect_bank_row(pool, case_id, record_id, record_type).await,
        _ => unreachable!(),
    }
}

async fn inspect_cdr_row(
    pool: &PgPool,
    case_id: Uuid,
    record_id: i64,
    record_type: EvidenceRecordType,
) -> AppResult<SourceInspectionPayload> {
    let row = sqlx::query(
        r#"
        SELECT
            r.id, r.case_id, c.crime_number, r.evidence_file_id,
            ef.file_name, ef.sha256_hash, ef.file_size_bytes, ef.first_read_at,
            r.source_row_number, r.calling_number, r.called_number, r.call_timestamp,
            r.duration_seconds, r.call_type, r.imei, r.imsi, r.cell_id,
            r.tower_location, r.operator, r.raw_calling_number, r.raw_called_number, r.is_duplicate
        FROM cdr_records r
        JOIN evidence_files ef ON ef.id = r.evidence_file_id
        JOIN cases c ON c.id = r.case_id
        WHERE r.id = $1 AND r.case_id = $2
        "#,
    )
    .bind(record_id)
    .bind(case_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("CDR record {record_id} not found in case {case_id}"),
        )
    })?;

    let ef_id: Uuid = row.try_get("evidence_file_id")?;
    let source_row_number: i32 = row.try_get("source_row_number")?;
    let calling_number: String = row.try_get("calling_number")?;
    let called_number: String = row.try_get("called_number")?;
    let call_timestamp: DateTime<Utc> = row.try_get("call_timestamp")?;
    let duration_seconds: i32 = row.try_get("duration_seconds")?;
    let call_type: String = row.try_get("call_type")?;
    let imei: Option<String> = row.try_get("imei")?;
    let imsi: Option<String> = row.try_get("imsi")?;
    let cell_id: Option<String> = row.try_get("cell_id")?;
    let tower_location: Option<String> = row.try_get("tower_location")?;
    let operator: Option<String> = row.try_get("operator")?;
    let raw_calling: String = row.try_get("raw_calling_number")?;
    let raw_called: String = row.try_get("raw_called_number")?;
    let is_duplicate: bool = row.try_get("is_duplicate")?;

    let mut raw_fields = Map::new();
    raw_fields.insert("sourceRowNumber".into(), json!(source_row_number));
    raw_fields.insert("callingNumber".into(), json!(calling_number));
    raw_fields.insert("calledNumber".into(), json!(called_number));
    raw_fields.insert("rawCallingNumber".into(), json!(raw_calling));
    raw_fields.insert("rawCalledNumber".into(), json!(raw_called));
    raw_fields.insert("callTimestamp".into(), json!(call_timestamp.to_rfc3339()));
    raw_fields.insert("durationSeconds".into(), json!(duration_seconds));
    raw_fields.insert("callType".into(), json!(call_type));
    raw_fields.insert("imei".into(), json!(imei));
    raw_fields.insert("imsi".into(), json!(imsi));
    raw_fields.insert("cellId".into(), json!(cell_id));
    raw_fields.insert("towerLocation".into(), json!(tower_location));
    raw_fields.insert("operator".into(), json!(operator));
    raw_fields.insert("isDuplicate".into(), json!(is_duplicate));

    let neighbors = sqlx::query(
        r#"
        SELECT source_row_number, calling_number, called_number, call_type, duration_seconds
        FROM cdr_records
        WHERE evidence_file_id = $1 AND source_row_number BETWEEN $2 AND $3 AND id <> $4
        ORDER BY source_row_number ASC
        LIMIT 4
        "#,
    )
    .bind(ef_id)
    .bind(source_row_number - 2)
    .bind(source_row_number + 2)
    .bind(record_id)
    .fetch_all(pool)
    .await?;

    let neighboring_row_summary = if neighbors.is_empty() {
        "No adjacent imported CDR rows in this file.".to_string()
    } else {
        neighbors
            .iter()
            .filter_map(|n| {
                let rn: i32 = n.try_get("source_row_number").ok()?;
                let a: String = n.try_get("calling_number").ok()?;
                let b: String = n.try_get("called_number").ok()?;
                let ct: String = n.try_get("call_type").ok()?;
                let dur: i32 = n.try_get("duration_seconds").ok()?;
                Some(format!("Row {rn}: {a} -> {b} ({ct}, {dur}s)"))
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let citation = SourceCitation {
        citation_id: format_citation_id("cdr_records", record_id),
        case_id,
        crime_number: row.try_get("crime_number")?,
        evidence_file_id: ef_id,
        file_name: row.try_get("file_name")?,
        sha256_hash: row.try_get("sha256_hash")?,
        record_type,
        record_table: "cdr_records".to_string(),
        record_id,
        location: format!("Row {source_row_number}"),
        snippet: format!(
            "{calling_number} -> {called_number} [{call_type}, {duration_seconds}s] at {}",
            call_timestamp.to_rfc3339()
        ),
        is_cross_case: false,
        is_ocr_extract: None,
        ocr_confidence: None,
    };

    Ok(SourceInspectionPayload {
        citation,
        raw_fields,
        neighboring_row_summary,
        file_size_bytes: row.try_get("file_size_bytes")?,
        first_read_at: row.try_get("first_read_at")?,
    })
}

async fn inspect_ipdr_row(
    pool: &PgPool,
    case_id: Uuid,
    record_id: i64,
    record_type: EvidenceRecordType,
) -> AppResult<SourceInspectionPayload> {
    let row = sqlx::query(
        r#"
        SELECT
            r.id, r.case_id, c.crime_number, r.evidence_file_id,
            ef.file_name, ef.sha256_hash, ef.file_size_bytes, ef.first_read_at,
            r.source_row_number, r.subscriber_number, r.source_ip, r.source_port,
            r.destination_ip, r.destination_port, r.public_ip, r.public_port,
            r.nat_type, r.session_start, r.session_end, r.data_volume_bytes,
            r.imei, r.cell_id, r.is_duplicate
        FROM ipdr_records r
        JOIN evidence_files ef ON ef.id = r.evidence_file_id
        JOIN cases c ON c.id = r.case_id
        WHERE r.id = $1 AND r.case_id = $2
        "#,
    )
    .bind(record_id)
    .bind(case_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("IPDR record {record_id} not found in case {case_id}"),
        )
    })?;

    let ef_id: Uuid = row.try_get("evidence_file_id")?;
    let source_row_number: i32 = row.try_get("source_row_number")?;
    let subscriber_number: Option<String> = row.try_get("subscriber_number")?;
    let source_ip: String = row.try_get("source_ip")?;
    let source_port: Option<i32> = row.try_get("source_port")?;
    let destination_ip: String = row.try_get("destination_ip")?;
    let destination_port: Option<i32> = row.try_get("destination_port")?;
    let public_ip: Option<String> = row.try_get("public_ip")?;
    let public_port: Option<i32> = row.try_get("public_port")?;
    let nat_type: Option<String> = row.try_get("nat_type")?;
    let session_start: DateTime<Utc> = row.try_get("session_start")?;
    let session_end: Option<DateTime<Utc>> = row.try_get("session_end")?;
    let data_volume_bytes: Option<i64> = row.try_get("data_volume_bytes")?;
    let imei: Option<String> = row.try_get("imei")?;
    let cell_id: Option<String> = row.try_get("cell_id")?;
    let is_duplicate: bool = row.try_get("is_duplicate")?;

    let mut raw_fields = Map::new();
    raw_fields.insert("sourceRowNumber".into(), json!(source_row_number));
    raw_fields.insert("subscriberNumber".into(), json!(subscriber_number));
    raw_fields.insert("sourceIp".into(), json!(source_ip));
    raw_fields.insert("sourcePort".into(), json!(source_port));
    raw_fields.insert("destinationIp".into(), json!(destination_ip));
    raw_fields.insert("destinationPort".into(), json!(destination_port));
    raw_fields.insert("publicIp".into(), json!(public_ip));
    raw_fields.insert("publicPort".into(), json!(public_port));
    raw_fields.insert("natType".into(), json!(nat_type));
    raw_fields.insert("sessionStart".into(), json!(session_start.to_rfc3339()));
    raw_fields.insert(
        "sessionEnd".into(),
        json!(session_end.map(|dt| dt.to_rfc3339())),
    );
    raw_fields.insert("dataVolumeBytes".into(), json!(data_volume_bytes));
    raw_fields.insert("imei".into(), json!(imei));
    raw_fields.insert("cellId".into(), json!(cell_id));
    raw_fields.insert("isDuplicate".into(), json!(is_duplicate));

    let neighbors = sqlx::query(
        r#"
        SELECT source_row_number, source_ip, public_ip, destination_ip
        FROM ipdr_records
        WHERE evidence_file_id = $1 AND source_row_number BETWEEN $2 AND $3 AND id <> $4
        ORDER BY source_row_number ASC
        LIMIT 4
        "#,
    )
    .bind(ef_id)
    .bind(source_row_number - 2)
    .bind(source_row_number + 2)
    .bind(record_id)
    .fetch_all(pool)
    .await?;

    let neighboring_row_summary = if neighbors.is_empty() {
        "No adjacent imported IPDR rows in this file.".to_string()
    } else {
        neighbors
            .iter()
            .filter_map(|n| {
                let rn: i32 = n.try_get("source_row_number").ok()?;
                let s: String = n.try_get("source_ip").ok()?;
                let p: Option<String> = n.try_get("public_ip").ok()?;
                let d: String = n.try_get("destination_ip").ok()?;
                let nat = p.map(|v| format!(" (NAT {v})")).unwrap_or_default();
                Some(format!("Row {rn}: {s}{nat} -> {d}"))
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let citation = SourceCitation {
        citation_id: format_citation_id("ipdr_records", record_id),
        case_id,
        crime_number: row.try_get("crime_number")?,
        evidence_file_id: ef_id,
        file_name: row.try_get("file_name")?,
        sha256_hash: row.try_get("sha256_hash")?,
        record_type,
        record_table: "ipdr_records".to_string(),
        record_id,
        location: format!("Row {source_row_number}"),
        snippet: format!(
            "{source_ip} -> {destination_ip} [{}] at {}",
            nat_type.unwrap_or_else(|| "IPDR".to_string()),
            session_start.to_rfc3339()
        ),
        is_cross_case: false,
        is_ocr_extract: None,
        ocr_confidence: None,
    };

    Ok(SourceInspectionPayload {
        citation,
        raw_fields,
        neighboring_row_summary,
        file_size_bytes: row.try_get("file_size_bytes")?,
        first_read_at: row.try_get("first_read_at")?,
    })
}

async fn inspect_caf_row(
    pool: &PgPool,
    case_id: Uuid,
    record_id: i64,
    record_type: EvidenceRecordType,
) -> AppResult<SourceInspectionPayload> {
    let row = sqlx::query(
        r#"
        SELECT
            r.id, r.case_id, c.crime_number, r.evidence_file_id,
            ef.file_name, ef.sha256_hash, ef.file_size_bytes, ef.first_read_at,
            r.source_row_or_page, r.phone_number, r.subscriber_name, r.father_or_spouse_name,
            r.date_of_birth, r.address, r.id_type, r.id_number,
            r.sim_iccid, r.imei_at_activation, r.activation_date, r.operator, r.circle
        FROM caf_records r
        JOIN evidence_files ef ON ef.id = r.evidence_file_id
        JOIN cases c ON c.id = r.case_id
        WHERE r.id = $1 AND r.case_id = $2
        "#,
    )
    .bind(record_id)
    .bind(case_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("CAF record {record_id} not found in case {case_id}"),
        )
    })?;

    let ef_id: Uuid = row.try_get("evidence_file_id")?;
    let location: String = row.try_get("source_row_or_page")?;
    let phone_number: String = row.try_get("phone_number")?;
    let subscriber_name: Option<String> = row.try_get("subscriber_name")?;
    let father_or_spouse_name: Option<String> = row.try_get("father_or_spouse_name")?;
    let date_of_birth: Option<String> = row.try_get("date_of_birth")?;
    let address: Option<String> = row.try_get("address")?;
    let id_type: Option<String> = row.try_get("id_type")?;
    let id_number: Option<String> = row.try_get("id_number")?;
    let sim_iccid: Option<String> = row.try_get("sim_iccid")?;
    let imei_at_activation: Option<String> = row.try_get("imei_at_activation")?;
    let activation_date: Option<String> = row.try_get("activation_date")?;
    let operator: Option<String> = row.try_get("operator")?;
    let circle: Option<String> = row.try_get("circle")?;

    let mut raw_fields = Map::new();
    raw_fields.insert("sourceRowOrPage".into(), json!(location));
    raw_fields.insert("phoneNumber".into(), json!(phone_number));
    raw_fields.insert("subscriberName".into(), json!(subscriber_name));
    raw_fields.insert("fatherOrSpouseName".into(), json!(father_or_spouse_name));
    raw_fields.insert("dateOfBirth".into(), json!(date_of_birth));
    raw_fields.insert("address".into(), json!(address));
    raw_fields.insert("idType".into(), json!(id_type));
    raw_fields.insert("idNumber".into(), json!(id_number));
    raw_fields.insert("simIccid".into(), json!(sim_iccid));
    raw_fields.insert("imeiAtActivation".into(), json!(imei_at_activation));
    raw_fields.insert("activationDate".into(), json!(activation_date));
    raw_fields.insert("operator".into(), json!(operator));
    raw_fields.insert("circle".into(), json!(circle));

    let neighbors = sqlx::query(
        r#"
        SELECT source_row_or_page, phone_number, subscriber_name
        FROM caf_records
        WHERE evidence_file_id = $1 AND id <> $2
        ORDER BY ABS(id - $2) ASC
        LIMIT 2
        "#,
    )
    .bind(ef_id)
    .bind(record_id)
    .fetch_all(pool)
    .await?;

    let neighboring_row_summary = if neighbors.is_empty() {
        "Single CAF entry in this source file.".to_string()
    } else {
        neighbors
            .iter()
            .filter_map(|n| {
                let loc: String = n.try_get("source_row_or_page").ok()?;
                let ph: String = n.try_get("phone_number").ok()?;
                let nm: Option<String> = n.try_get("subscriber_name").ok()?;
                Some(format!(
                    "{loc}: {ph} ({})",
                    nm.unwrap_or_else(|| "Unknown".to_string())
                ))
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let citation = SourceCitation {
        citation_id: format_citation_id("caf_records", record_id),
        case_id,
        crime_number: row.try_get("crime_number")?,
        evidence_file_id: ef_id,
        file_name: row.try_get("file_name")?,
        sha256_hash: row.try_get("sha256_hash")?,
        record_type,
        record_table: "caf_records".to_string(),
        record_id,
        location,
        snippet: format!(
            "CAF {phone_number} — {} ({})",
            subscriber_name.unwrap_or_else(|| "Unknown".to_string()),
            operator.unwrap_or_else(|| "Unknown".to_string())
        ),
        is_cross_case: false,
        is_ocr_extract: None,
        ocr_confidence: None,
    };

    Ok(SourceInspectionPayload {
        citation,
        raw_fields,
        neighboring_row_summary,
        file_size_bytes: row.try_get("file_size_bytes")?,
        first_read_at: row.try_get("first_read_at")?,
    })
}

async fn inspect_bank_row(
    pool: &PgPool,
    case_id: Uuid,
    record_id: i64,
    record_type: EvidenceRecordType,
) -> AppResult<SourceInspectionPayload> {
    let row = sqlx::query(
        r#"
        SELECT
            r.id, r.case_id, c.crime_number, r.evidence_file_id,
            ef.file_name, ef.sha256_hash, ef.file_size_bytes, ef.first_read_at,
            r.source_row_or_page, r.account_number, r.bank_name, r.txn_date,
            r.narration,
            r.debit_amount::float8 AS debit_amount,
            r.credit_amount::float8 AS credit_amount,
            r.balance_amount::float8 AS balance_amount,
            r.mode, r.counterparty, r.reference_number, r.is_duplicate
        FROM bank_transactions r
        JOIN evidence_files ef ON ef.id = r.evidence_file_id
        JOIN cases c ON c.id = r.case_id
        WHERE r.id = $1 AND r.case_id = $2
        "#,
    )
    .bind(record_id)
    .bind(case_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("Bank transaction {record_id} not found in case {case_id}"),
        )
    })?;

    let ef_id: Uuid = row.try_get("evidence_file_id")?;
    let location: String = row.try_get("source_row_or_page")?;
    let account_number: Option<String> = row.try_get("account_number")?;
    let bank_name: Option<String> = row.try_get("bank_name")?;
    let txn_date: DateTime<Utc> = row.try_get("txn_date")?;
    let narration: String = row.try_get("narration")?;
    let debit_amount: Option<f64> = row.try_get("debit_amount")?;
    let credit_amount: Option<f64> = row.try_get("credit_amount")?;
    let balance_amount: Option<f64> = row.try_get("balance_amount")?;
    let mode: Option<String> = row.try_get("mode")?;
    let counterparty: Option<String> = row.try_get("counterparty")?;
    let reference_number: Option<String> = row.try_get("reference_number")?;
    let is_duplicate: bool = row.try_get("is_duplicate")?;

    let mut raw_fields = Map::new();
    raw_fields.insert("sourceRowOrPage".into(), json!(location));
    raw_fields.insert("accountNumber".into(), json!(account_number));
    raw_fields.insert("bankName".into(), json!(bank_name));
    raw_fields.insert("txnDate".into(), json!(txn_date.to_rfc3339()));
    raw_fields.insert("narration".into(), json!(narration));
    raw_fields.insert("debitAmount".into(), json!(debit_amount));
    raw_fields.insert("creditAmount".into(), json!(credit_amount));
    raw_fields.insert("balanceAmount".into(), json!(balance_amount));
    raw_fields.insert("mode".into(), json!(mode));
    raw_fields.insert("counterparty".into(), json!(counterparty));
    raw_fields.insert("referenceNumber".into(), json!(reference_number));
    raw_fields.insert("isDuplicate".into(), json!(is_duplicate));

    let neighbors = sqlx::query(
        r#"
        SELECT source_row_or_page, txn_date, debit_amount::float8 AS debit_amount,
               credit_amount::float8 AS credit_amount, narration
        FROM bank_transactions
        WHERE evidence_file_id = $1 AND id <> $2
        ORDER BY ABS(id - $2) ASC
        LIMIT 2
        "#,
    )
    .bind(ef_id)
    .bind(record_id)
    .fetch_all(pool)
    .await?;

    let neighboring_row_summary = if neighbors.is_empty() {
        "No adjacent imported bank transactions in this file.".to_string()
    } else {
        neighbors
            .iter()
            .filter_map(|n| {
                let loc: String = n.try_get("source_row_or_page").ok()?;
                let d: Option<f64> = n.try_get("debit_amount").ok()?;
                let c: Option<f64> = n.try_get("credit_amount").ok()?;
                let narr: String = n.try_get("narration").ok()?;
                let amt = match (d, c) {
                    (Some(v), _) => format!("DR {v:.2}"),
                    (_, Some(v)) => format!("CR {v:.2}"),
                    _ => "0.00".to_string(),
                };
                Some(format!(
                    "{loc}: {amt} ({})",
                    crate::parsers::normalizers::truncate_excerpt(&narr, 50)
                ))
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let amt_str = match (debit_amount, credit_amount) {
        (Some(d), _) => format!("DR INR {d:.2}"),
        (_, Some(c)) => format!("CR INR {c:.2}"),
        _ => "INR 0.00".to_string(),
    };

    let citation = SourceCitation {
        citation_id: format_citation_id("bank_transactions", record_id),
        case_id,
        crime_number: row.try_get("crime_number")?,
        evidence_file_id: ef_id,
        file_name: row.try_get("file_name")?,
        sha256_hash: row.try_get("sha256_hash")?,
        record_type,
        record_table: "bank_transactions".to_string(),
        record_id,
        location,
        snippet: format!(
            "{amt_str} [{}] at {} — {}",
            mode.unwrap_or_else(|| "OTHER".to_string()),
            txn_date.to_rfc3339(),
            crate::parsers::normalizers::truncate_excerpt(&narration, 90)
        ),
        is_cross_case: false,
        is_ocr_extract: None,
        ocr_confidence: None,
    };

    Ok(SourceInspectionPayload {
        citation,
        raw_fields,
        neighboring_row_summary,
        file_size_bytes: row.try_get("file_size_bytes")?,
        first_read_at: row.try_get("first_read_at")?,
    })
}
