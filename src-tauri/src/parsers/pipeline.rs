//! Batched PostgreSQL Evidence Parsing Pipeline (FR-3.3, FR-3.5, FR-5.1..FR-5.6).
//!
//! Orchestrates parsing of selected `evidence_files` using fast `UNNEST` bulk
//! inserts, populates `parse_rejections` and `case_indicators`, records
//! resumable checkpoints in `parse_jobs`, updates `evidence_files` statistics,
//! and isolates per-file errors so one malformed file never interrupts others.

use crate::contracts::{
    BatchParseResult, EvidenceFileFormat, EvidenceFileStatus, EvidenceRecordType, FileParseSummary,
    RejectedRowInfo,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::bank::{parse_bank_file, ParsedBankRow};
use crate::parsers::caf::{parse_caf_file, ParsedCafRow};
use crate::parsers::cdr::{parse_cdr_file, ParsedCdrRow};
use crate::parsers::ipdr::{parse_ipdr_file, ParsedIpdrRow};
use crate::parsers::normalizers::extract_embedded_indian_phones;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use std::time::Instant;
use uuid::Uuid;

const BULK_CHUNK_SIZE: usize = 5_000;
const MAX_SUMMARY_REJECTIONS: usize = 500;

struct IndicatorEntry {
    indicator_type: &'static str,
    normalized_value: String,
    source_location: String,
    record_table: &'static str,
    record_id: i64,
}

#[derive(Default)]
struct IndicatorCollector {
    seen: HashSet<(&'static str, String)>,
    entries: Vec<IndicatorEntry>,
}

impl IndicatorCollector {
    fn add(
        &mut self,
        indicator_type: &'static str,
        value: &str,
        source_location: String,
        record_table: &'static str,
        record_id: i64,
    ) {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return;
        }
        let normalized = match indicator_type {
            "NAME" | "BANK_ACCOUNT" => trimmed.to_ascii_uppercase(),
            _ => trimmed.to_string(),
        };
        if indicator_type == "IP"
            && matches!(normalized.as_str(), "0.0.0.0" | "::" | "127.0.0.1" | "::1")
        {
            return;
        }
        if indicator_type == "NAME" && normalized.len() < 3 {
            return;
        }
        if self.seen.insert((indicator_type, normalized.clone())) {
            self.entries.push(IndicatorEntry {
                indicator_type,
                normalized_value: normalized,
                source_location,
                record_table,
                record_id,
            });
        }
    }
}

/// Bulk-insert parsed CDR records and deduplicated `case_indicators` inside an active transaction.
/// Uses chunked PostgreSQL `UNNEST` for high-throughput 100k+ row ingestion.
pub async fn bulk_insert_cdr_records(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    owner_user_id: Uuid,
    evidence_file_id: Uuid,
    records: &[ParsedCdrRow],
) -> AppResult<usize> {
    let mut indicators = IndicatorCollector::default();
    let mut total_inserted = 0usize;

    for chunk in records.chunks(BULK_CHUNK_SIZE) {
        let len = chunk.len();
        let mut row_nums = Vec::with_capacity(len);
        let mut calling = Vec::with_capacity(len);
        let mut called = Vec::with_capacity(len);
        let mut timestamps: Vec<DateTime<Utc>> = Vec::with_capacity(len);
        let mut durations = Vec::with_capacity(len);
        let mut call_types = Vec::with_capacity(len);
        let mut imeis: Vec<Option<String>> = Vec::with_capacity(len);
        let mut imsis: Vec<Option<String>> = Vec::with_capacity(len);
        let mut cell_ids: Vec<Option<String>> = Vec::with_capacity(len);
        let mut towers: Vec<Option<String>> = Vec::with_capacity(len);
        let mut operators: Vec<Option<String>> = Vec::with_capacity(len);
        let mut raw_calling = Vec::with_capacity(len);
        let mut raw_called = Vec::with_capacity(len);
        let mut is_dups = Vec::with_capacity(len);

        for r in chunk {
            row_nums.push(r.source_row_number);
            calling.push(r.calling_number.clone());
            called.push(r.called_number.clone());
            timestamps.push(r.call_timestamp);
            durations.push(r.duration_seconds);
            call_types.push(r.call_type.clone());
            imeis.push(r.imei.clone());
            imsis.push(r.imsi.clone());
            cell_ids.push(r.cell_id.clone());
            towers.push(r.tower_location.clone());
            operators.push(r.operator.clone());
            raw_calling.push(r.raw_calling_number.clone());
            raw_called.push(r.raw_called_number.clone());
            is_dups.push(r.is_duplicate);
        }

        let inserted_ids: Vec<i64> = sqlx::query_scalar(
            r#"
            INSERT INTO cdr_records (
                case_id, evidence_file_id, source_row_number,
                calling_number, called_number, call_timestamp,
                duration_seconds, call_type, imei, imsi,
                cell_id, tower_location, operator,
                raw_calling_number, raw_called_number, is_duplicate
            )
            SELECT $1, $2, u.*
            FROM UNNEST(
                $3::int4[], $4::text[], $5::text[], $6::timestamptz[],
                $7::int4[], $8::text[], $9::text[], $10::text[],
                $11::text[], $12::text[], $13::text[],
                $14::text[], $15::text[], $16::bool[]
            ) AS u
            RETURNING id
            "#,
        )
        .bind(case_id)
        .bind(evidence_file_id)
        .bind(&row_nums)
        .bind(&calling)
        .bind(&called)
        .bind(&timestamps)
        .bind(&durations)
        .bind(&call_types)
        .bind(&imeis)
        .bind(&imsis)
        .bind(&cell_ids)
        .bind(&towers)
        .bind(&operators)
        .bind(&raw_calling)
        .bind(&raw_called)
        .bind(&is_dups)
        .fetch_all(&mut **tx)
        .await?;

        total_inserted += inserted_ids.len();

        for (r, rec_id) in chunk.iter().zip(inserted_ids.into_iter()) {
            let loc = format!("Row {}", r.source_row_number);
            indicators.add(
                "PHONE",
                &r.calling_number,
                loc.clone(),
                "cdr_records",
                rec_id,
            );
            indicators.add(
                "PHONE",
                &r.called_number,
                loc.clone(),
                "cdr_records",
                rec_id,
            );
            if let Some(ref imei) = r.imei {
                indicators.add("IMEI", imei, loc, "cdr_records", rec_id);
            }
        }
    }

    bulk_insert_indicators(
        tx,
        case_id,
        owner_user_id,
        evidence_file_id,
        &indicators.entries,
    )
    .await?;
    Ok(total_inserted)
}

/// Bulk-insert parsed IPDR records and deduplicated `case_indicators`.
pub async fn bulk_insert_ipdr_records(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    owner_user_id: Uuid,
    evidence_file_id: Uuid,
    records: &[ParsedIpdrRow],
) -> AppResult<usize> {
    let mut indicators = IndicatorCollector::default();
    let mut total_inserted = 0usize;

    for chunk in records.chunks(BULK_CHUNK_SIZE) {
        let len = chunk.len();
        let mut row_nums = Vec::with_capacity(len);
        let mut subscribers: Vec<Option<String>> = Vec::with_capacity(len);
        let mut src_ips = Vec::with_capacity(len);
        let mut src_ports: Vec<Option<i32>> = Vec::with_capacity(len);
        let mut dst_ips = Vec::with_capacity(len);
        let mut dst_ports: Vec<Option<i32>> = Vec::with_capacity(len);
        let mut pub_ips: Vec<Option<String>> = Vec::with_capacity(len);
        let mut pub_ports: Vec<Option<i32>> = Vec::with_capacity(len);
        let mut nat_types: Vec<Option<String>> = Vec::with_capacity(len);
        let mut starts: Vec<DateTime<Utc>> = Vec::with_capacity(len);
        let mut ends: Vec<Option<DateTime<Utc>>> = Vec::with_capacity(len);
        let mut volumes: Vec<Option<i64>> = Vec::with_capacity(len);
        let mut imeis: Vec<Option<String>> = Vec::with_capacity(len);
        let mut cell_ids: Vec<Option<String>> = Vec::with_capacity(len);
        let mut is_dups = Vec::with_capacity(len);

        for r in chunk {
            row_nums.push(r.source_row_number);
            subscribers.push(r.subscriber_number.clone());
            src_ips.push(r.source_ip.clone());
            src_ports.push(r.source_port);
            dst_ips.push(r.destination_ip.clone());
            dst_ports.push(r.destination_port);
            pub_ips.push(r.public_ip.clone());
            pub_ports.push(r.public_port);
            nat_types.push(r.nat_type.clone());
            starts.push(r.session_start);
            ends.push(r.session_end);
            volumes.push(r.data_volume_bytes);
            imeis.push(r.imei.clone());
            cell_ids.push(r.cell_id.clone());
            is_dups.push(r.is_duplicate);
        }

        let inserted_ids: Vec<i64> = sqlx::query_scalar(
            r#"
            INSERT INTO ipdr_records (
                case_id, evidence_file_id, source_row_number,
                subscriber_number, source_ip, source_port,
                destination_ip, destination_port, public_ip, public_port,
                nat_type, session_start, session_end, data_volume_bytes,
                imei, cell_id, is_duplicate
            )
            SELECT $1, $2, u.*
            FROM UNNEST(
                $3::int4[], $4::text[], $5::text[], $6::int4[],
                $7::text[], $8::int4[], $9::text[], $10::int4[],
                $11::text[], $12::timestamptz[], $13::timestamptz[], $14::int8[],
                $15::text[], $16::text[], $17::bool[]
            ) AS u
            RETURNING id
            "#,
        )
        .bind(case_id)
        .bind(evidence_file_id)
        .bind(&row_nums)
        .bind(&subscribers)
        .bind(&src_ips)
        .bind(&src_ports)
        .bind(&dst_ips)
        .bind(&dst_ports)
        .bind(&pub_ips)
        .bind(&pub_ports)
        .bind(&nat_types)
        .bind(&starts)
        .bind(&ends)
        .bind(&volumes)
        .bind(&imeis)
        .bind(&cell_ids)
        .bind(&is_dups)
        .fetch_all(&mut **tx)
        .await?;

        total_inserted += inserted_ids.len();

        for (r, rec_id) in chunk.iter().zip(inserted_ids.into_iter()) {
            let loc = format!("Row {}", r.source_row_number);
            if let Some(ref sub) = r.subscriber_number {
                indicators.add("PHONE", sub, loc.clone(), "ipdr_records", rec_id);
            }
            if let Some(ref imei) = r.imei {
                indicators.add("IMEI", imei, loc.clone(), "ipdr_records", rec_id);
            }
            indicators.add("IP", &r.source_ip, loc.clone(), "ipdr_records", rec_id);
            if let Some(ref pub_ip) = r.public_ip {
                indicators.add("IP", pub_ip, loc.clone(), "ipdr_records", rec_id);
            }
            indicators.add("IP", &r.destination_ip, loc, "ipdr_records", rec_id);
        }
    }

    bulk_insert_indicators(
        tx,
        case_id,
        owner_user_id,
        evidence_file_id,
        &indicators.entries,
    )
    .await?;
    Ok(total_inserted)
}

/// Bulk-insert parsed CAF records and deduplicated `case_indicators`.
pub async fn bulk_insert_caf_records(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    owner_user_id: Uuid,
    evidence_file_id: Uuid,
    records: &[ParsedCafRow],
) -> AppResult<usize> {
    let mut indicators = IndicatorCollector::default();
    let mut total_inserted = 0usize;

    for chunk in records.chunks(BULK_CHUNK_SIZE) {
        let len = chunk.len();
        let mut locs = Vec::with_capacity(len);
        let mut phones = Vec::with_capacity(len);
        let mut names: Vec<Option<String>> = Vec::with_capacity(len);
        let mut fathers: Vec<Option<String>> = Vec::with_capacity(len);
        let mut dobs: Vec<Option<String>> = Vec::with_capacity(len);
        let mut addrs: Vec<Option<String>> = Vec::with_capacity(len);
        let mut id_types: Vec<Option<String>> = Vec::with_capacity(len);
        let mut id_nums: Vec<Option<String>> = Vec::with_capacity(len);
        let mut iccids: Vec<Option<String>> = Vec::with_capacity(len);
        let mut imeis: Vec<Option<String>> = Vec::with_capacity(len);
        let mut act_dates: Vec<Option<String>> = Vec::with_capacity(len);
        let mut ops: Vec<Option<String>> = Vec::with_capacity(len);
        let mut circles: Vec<Option<String>> = Vec::with_capacity(len);

        for r in chunk {
            locs.push(r.source_row_or_page.clone());
            phones.push(r.phone_number.clone());
            names.push(r.subscriber_name.clone());
            fathers.push(r.father_or_spouse_name.clone());
            dobs.push(r.date_of_birth.clone());
            addrs.push(r.address.clone());
            id_types.push(r.id_type.clone());
            id_nums.push(r.id_number.clone());
            iccids.push(r.sim_iccid.clone());
            imeis.push(r.imei_at_activation.clone());
            act_dates.push(r.activation_date.clone());
            ops.push(r.operator.clone());
            circles.push(r.circle.clone());
        }

        let inserted_ids: Vec<i64> = sqlx::query_scalar(
            r#"
            INSERT INTO caf_records (
                case_id, evidence_file_id, source_row_or_page,
                phone_number, subscriber_name, father_or_spouse_name,
                date_of_birth, address, id_type, id_number,
                sim_iccid, imei_at_activation, activation_date,
                operator, circle
            )
            SELECT $1, $2, u.*
            FROM UNNEST(
                $3::text[], $4::text[], $5::text[], $6::text[],
                $7::text[], $8::text[], $9::text[], $10::text[],
                $11::text[], $12::text[], $13::text[], $14::text[], $15::text[]
            ) AS u
            RETURNING id
            "#,
        )
        .bind(case_id)
        .bind(evidence_file_id)
        .bind(&locs)
        .bind(&phones)
        .bind(&names)
        .bind(&fathers)
        .bind(&dobs)
        .bind(&addrs)
        .bind(&id_types)
        .bind(&id_nums)
        .bind(&iccids)
        .bind(&imeis)
        .bind(&act_dates)
        .bind(&ops)
        .bind(&circles)
        .fetch_all(&mut **tx)
        .await?;

        total_inserted += inserted_ids.len();

        for (r, rec_id) in chunk.iter().zip(inserted_ids.into_iter()) {
            let loc = r.source_row_or_page.clone();
            indicators.add("PHONE", &r.phone_number, loc.clone(), "caf_records", rec_id);
            if let Some(ref imei) = r.imei_at_activation {
                indicators.add("IMEI", imei, loc.clone(), "caf_records", rec_id);
            }
            if let Some(ref name) = r.subscriber_name {
                indicators.add("NAME", name, loc, "caf_records", rec_id);
            }
        }
    }

    bulk_insert_indicators(
        tx,
        case_id,
        owner_user_id,
        evidence_file_id,
        &indicators.entries,
    )
    .await?;
    Ok(total_inserted)
}

/// Bulk-insert parsed bank transactions and deduplicated `case_indicators`.
pub async fn bulk_insert_bank_transactions(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    owner_user_id: Uuid,
    evidence_file_id: Uuid,
    records: &[ParsedBankRow],
) -> AppResult<usize> {
    let mut indicators = IndicatorCollector::default();
    let mut total_inserted = 0usize;

    for chunk in records.chunks(BULK_CHUNK_SIZE) {
        let len = chunk.len();
        let mut locs = Vec::with_capacity(len);
        let mut accts: Vec<Option<String>> = Vec::with_capacity(len);
        let mut banks: Vec<Option<String>> = Vec::with_capacity(len);
        let mut dates: Vec<DateTime<Utc>> = Vec::with_capacity(len);
        let mut narrs = Vec::with_capacity(len);
        let mut debits: Vec<Option<Decimal>> = Vec::with_capacity(len);
        let mut credits: Vec<Option<Decimal>> = Vec::with_capacity(len);
        let mut balances: Vec<Option<Decimal>> = Vec::with_capacity(len);
        let mut modes: Vec<Option<String>> = Vec::with_capacity(len);
        let mut parties: Vec<Option<String>> = Vec::with_capacity(len);
        let mut refs: Vec<Option<String>> = Vec::with_capacity(len);
        let mut is_dups = Vec::with_capacity(len);

        for r in chunk {
            locs.push(r.source_row_or_page.clone());
            accts.push(r.account_number.clone());
            banks.push(r.bank_name.clone());
            dates.push(r.txn_date);
            narrs.push(r.narration.clone());
            debits.push(r.debit_amount.and_then(f64_to_decimal));
            credits.push(r.credit_amount.and_then(f64_to_decimal));
            balances.push(r.balance_amount.and_then(f64_to_decimal));
            modes.push(r.mode.clone());
            parties.push(r.counterparty.clone());
            refs.push(r.reference_number.clone());
            is_dups.push(r.is_duplicate);
        }

        let inserted_ids: Vec<i64> = sqlx::query_scalar(
            r#"
            INSERT INTO bank_transactions (
                case_id, evidence_file_id, source_row_or_page,
                account_number, bank_name, txn_date, narration,
                debit_amount, credit_amount, balance_amount,
                mode, counterparty, reference_number, is_duplicate
            )
            SELECT $1, $2, u.*
            FROM UNNEST(
                $3::text[], $4::text[], $5::text[], $6::timestamptz[],
                $7::text[], $8::numeric[], $9::numeric[], $10::numeric[],
                $11::text[], $12::text[], $13::text[], $14::bool[]
            ) AS u
            RETURNING id
            "#,
        )
        .bind(case_id)
        .bind(evidence_file_id)
        .bind(&locs)
        .bind(&accts)
        .bind(&banks)
        .bind(&dates)
        .bind(&narrs)
        .bind(&debits)
        .bind(&credits)
        .bind(&balances)
        .bind(&modes)
        .bind(&parties)
        .bind(&refs)
        .bind(&is_dups)
        .fetch_all(&mut **tx)
        .await?;

        total_inserted += inserted_ids.len();

        for (r, rec_id) in chunk.iter().zip(inserted_ids.into_iter()) {
            let loc = r.source_row_or_page.clone();
            if let Some(ref acct) = r.account_number {
                indicators.add(
                    "BANK_ACCOUNT",
                    acct,
                    loc.clone(),
                    "bank_transactions",
                    rec_id,
                );
            }
            if let Some(ref cp) = r.counterparty {
                indicators.add("NAME", cp, loc.clone(), "bank_transactions", rec_id);
            }
            for phone in extract_embedded_indian_phones(&r.narration) {
                indicators.add("PHONE", &phone, loc.clone(), "bank_transactions", rec_id);
            }
        }
    }

    bulk_insert_indicators(
        tx,
        case_id,
        owner_user_id,
        evidence_file_id,
        &indicators.entries,
    )
    .await?;
    Ok(total_inserted)
}

/// Bulk-insert rejected row details into `parse_rejections`.
pub async fn bulk_insert_rejections(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    evidence_file_id: Uuid,
    rejections: &[RejectedRowInfo],
) -> AppResult<()> {
    for chunk in rejections.chunks(BULK_CHUNK_SIZE) {
        let mut rows = Vec::with_capacity(chunk.len());
        let mut excerpts = Vec::with_capacity(chunk.len());
        let mut reasons = Vec::with_capacity(chunk.len());
        for r in chunk {
            rows.push(r.row_number.max(1));
            excerpts.push(r.raw_excerpt.clone());
            reasons.push(r.reason.clone());
        }
        sqlx::query(
            r#"
            INSERT INTO parse_rejections (case_id, evidence_file_id, row_number, raw_excerpt, reason)
            SELECT $1, $2, u.*
            FROM UNNEST($3::int4[], $4::text[], $5::text[]) AS u
            "#,
        )
        .bind(case_id)
        .bind(evidence_file_id)
        .bind(&rows)
        .bind(&excerpts)
        .bind(&reasons)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn bulk_insert_indicators(
    tx: &mut Transaction<'_, Postgres>,
    case_id: Uuid,
    owner_user_id: Uuid,
    evidence_file_id: Uuid,
    entries: &[IndicatorEntry],
) -> AppResult<()> {
    for chunk in entries.chunks(BULK_CHUNK_SIZE) {
        let mut types = Vec::with_capacity(chunk.len());
        let mut vals = Vec::with_capacity(chunk.len());
        let mut locs = Vec::with_capacity(chunk.len());
        let mut tables = Vec::with_capacity(chunk.len());
        let mut rec_ids = Vec::with_capacity(chunk.len());

        for e in chunk {
            types.push(e.indicator_type);
            vals.push(e.normalized_value.clone());
            locs.push(e.source_location.clone());
            tables.push(e.record_table);
            rec_ids.push(e.record_id);
        }

        sqlx::query(
            r#"
            INSERT INTO case_indicators (
                case_id, owner_user_id, indicator_type, normalized_value,
                evidence_file_id, source_location, record_table, record_id
            )
            SELECT $1, $2, u.ind_type, u.norm_val, $3, u.src_loc, u.rec_table, u.rec_id
            FROM UNNEST($4::text[], $5::text[], $6::text[], $7::text[], $8::int8[])
                AS u(ind_type, norm_val, src_loc, rec_table, rec_id)
            "#,
        )
        .bind(case_id)
        .bind(owner_user_id)
        .bind(evidence_file_id)
        .bind(&types)
        .bind(&vals)
        .bind(&locs)
        .bind(&tables)
        .bind(&rec_ids)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

fn f64_to_decimal(v: f64) -> Option<Decimal> {
    if !v.is_finite() {
        return None;
    }
    Decimal::from_str(&format!("{v:.2}")).ok()
}

async fn clear_existing_file_records(
    tx: &mut Transaction<'_, Postgres>,
    evidence_file_id: Uuid,
) -> AppResult<()> {
    sqlx::query("DELETE FROM case_indicators WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM parse_rejections WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM cdr_records WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM ipdr_records WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM caf_records WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM bank_transactions WHERE evidence_file_id = $1")
        .bind(evidence_file_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

struct EvidenceRowMeta {
    id: Uuid,
    file_name: String,
    absolute_path: String,
    sha256_hash: String,
    file_format: EvidenceFileFormat,
    confirmed_record_type: EvidenceRecordType,
}

/// Orchestrate parsing of a user-selected subset of `evidence_files` for a case.
///
/// Fault-isolated per file: a malformed, unreadable, or unsupported file is
/// logged and marked in `evidence_files` / `parse_rejections` without stopping
/// the remaining files in the batch.
pub async fn parse_selected_files(
    pool: &PgPool,
    case_id: Uuid,
    user_id: Uuid,
    file_ids: &[Uuid],
) -> AppResult<BatchParseResult> {
    let owner_user_id: Option<Uuid> =
        sqlx::query_scalar("SELECT owner_user_id FROM cases WHERE id = $1")
            .bind(case_id)
            .fetch_optional(pool)
            .await?;

    let owner_user_id = owner_user_id.ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("Case {case_id} not found for parsing"),
        )
    })?;

    let initial_checkpoint = serde_json::json!({
        "totalFiles": file_ids.len(),
        "completedFiles": 0,
        "failedFiles": 0,
    });

    let job_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO parse_jobs (case_id, initiated_by, status, selected_file_ids, processed_file_ids, checkpoint_json)
        VALUES ($1, $2, 'RUNNING', $3, '{}', $4)
        RETURNING id
        "#,
    )
    .bind(case_id)
    .bind(user_id)
    .bind(file_ids)
    .bind(&initial_checkpoint)
    .fetch_one(pool)
    .await?;

    let mut summaries: Vec<FileParseSummary> = Vec::with_capacity(file_ids.len());
    let mut processed_ids: Vec<Uuid> = Vec::with_capacity(file_ids.len());
    let mut total_rows_read = 0i32;
    let mut total_rows_imported = 0i32;
    let mut total_rows_rejected = 0i32;
    let mut succeeded_files = 0usize;
    let mut failed_files = 0usize;

    for &file_id in file_ids {
        let start = Instant::now();

        let row_opt = sqlx::query(
            r#"
            SELECT id, file_name, absolute_path, sha256_hash, file_format, confirmed_record_type
            FROM evidence_files
            WHERE id = $1 AND case_id = $2
            "#,
        )
        .bind(file_id)
        .bind(case_id)
        .fetch_optional(pool)
        .await?;

        let Some(row) = row_opt else {
            failed_files += 1;
            summaries.push(FileParseSummary {
                evidence_file_id: file_id,
                file_name: "<missing>".to_string(),
                record_type: EvidenceRecordType::Other,
                sha256_hash: String::new(),
                rows_read: 0,
                rows_imported: 0,
                rows_duplicate: 0,
                rows_rejected: 0,
                warnings: vec![format!(
                    "Evidence file {file_id} not found in case {case_id}"
                )],
                rejected_rows: Vec::new(),
                duration_ms: start.elapsed().as_millis() as u64,
            });
            continue;
        };

        let meta = EvidenceRowMeta {
            id: row.try_get("id")?,
            file_name: row.try_get("file_name")?,
            absolute_path: row.try_get("absolute_path")?,
            sha256_hash: row.try_get("sha256_hash")?,
            file_format: EvidenceFileFormat::from_db_str(
                row.try_get::<String, _>("file_format")?.as_str(),
            ),
            confirmed_record_type: EvidenceRecordType::from_db_str(
                row.try_get::<String, _>("confirmed_record_type")?.as_str(),
            ),
        };

        // Guard unsupported / OCR-required / unclassified files gracefully without interrupting batch
        if matches!(meta.file_format, EvidenceFileFormat::Unsupported) {
            failed_files += 1;
            let warn = format!("Skipped '{}': unsupported file format", meta.file_name);
            update_evidence_status(
                pool,
                meta.id,
                EvidenceFileStatus::Unsupported,
                0,
                0,
                0,
                &[warn.clone()],
                Some("Unsupported file format"),
            )
            .await?;
            summaries.push(FileParseSummary {
                evidence_file_id: meta.id,
                file_name: meta.file_name,
                record_type: meta.confirmed_record_type,
                sha256_hash: meta.sha256_hash,
                rows_read: 0,
                rows_imported: 0,
                rows_duplicate: 0,
                rows_rejected: 0,
                warnings: vec![warn],
                rejected_rows: Vec::new(),
                duration_ms: start.elapsed().as_millis() as u64,
            });
            processed_ids.push(meta.id);
            update_job_checkpoint(
                pool,
                job_id,
                &processed_ids,
                file_ids.len(),
                succeeded_files,
                failed_files,
            )
            .await?;
            continue;
        }

        if matches!(
            meta.file_format,
            EvidenceFileFormat::PdfScanned | EvidenceFileFormat::Image
        ) {
            failed_files += 1;
            let warn = format!(
                "Skipped '{}': scanned PDF/image requires OCR before structured parsing",
                meta.file_name
            );
            update_evidence_status(
                pool,
                meta.id,
                EvidenceFileStatus::NeedsOcr,
                0,
                0,
                0,
                &[warn.clone()],
                Some("Requires OCR"),
            )
            .await?;
            summaries.push(FileParseSummary {
                evidence_file_id: meta.id,
                file_name: meta.file_name,
                record_type: meta.confirmed_record_type,
                sha256_hash: meta.sha256_hash,
                rows_read: 0,
                rows_imported: 0,
                rows_duplicate: 0,
                rows_rejected: 0,
                warnings: vec![warn],
                rejected_rows: Vec::new(),
                duration_ms: start.elapsed().as_millis() as u64,
            });
            processed_ids.push(meta.id);
            update_job_checkpoint(
                pool,
                job_id,
                &processed_ids,
                file_ids.len(),
                succeeded_files,
                failed_files,
            )
            .await?;
            continue;
        }

        if meta.confirmed_record_type == EvidenceRecordType::Other {
            failed_files += 1;
            let warn = format!(
                "Skipped '{}': record type is OTHER; reclassify to CDR, IPDR, CAF, or BANK_STATEMENT",
                meta.file_name
            );
            update_evidence_status(
                pool,
                meta.id,
                EvidenceFileStatus::Error,
                0,
                0,
                0,
                &[warn.clone()],
                Some("Unclassified record type OTHER"),
            )
            .await?;
            summaries.push(FileParseSummary {
                evidence_file_id: meta.id,
                file_name: meta.file_name,
                record_type: meta.confirmed_record_type,
                sha256_hash: meta.sha256_hash,
                rows_read: 0,
                rows_imported: 0,
                rows_duplicate: 0,
                rows_rejected: 0,
                warnings: vec![warn],
                rejected_rows: Vec::new(),
                duration_ms: start.elapsed().as_millis() as u64,
            });
            processed_ids.push(meta.id);
            update_job_checkpoint(
                pool,
                job_id,
                &processed_ids,
                file_ids.len(),
                succeeded_files,
                failed_files,
            )
            .await?;
            continue;
        }

        // Mark as PARSING
        sqlx::query("UPDATE evidence_files SET status = 'PARSING' WHERE id = $1")
            .bind(meta.id)
            .execute(pool)
            .await?;

        match parse_and_persist_single_file(pool, case_id, owner_user_id, &meta, start).await {
            Ok((summary, had_zero_import_with_rejections)) => {
                total_rows_read += summary.rows_read;
                total_rows_imported += summary.rows_imported;
                total_rows_rejected += summary.rows_rejected;
                if had_zero_import_with_rejections {
                    failed_files += 1;
                } else {
                    succeeded_files += 1;
                }
                summaries.push(summary);
            }
            Err(err) => {
                failed_files += 1;
                let rej = RejectedRowInfo {
                    row_number: 1,
                    raw_excerpt: meta.file_name.clone(),
                    reason: err.message.clone(),
                };
                // Best-effort record file-level parse rejection so zero errors vanish silently
                if let Ok(mut tx) = pool.begin().await {
                    let _ = clear_existing_file_records(&mut tx, meta.id).await;
                    let _ = bulk_insert_rejections(
                        &mut tx,
                        case_id,
                        meta.id,
                        std::slice::from_ref(&rej),
                    )
                    .await;
                    let _ = tx.commit().await;
                }
                let warn = format!("Failed to parse '{}': {}", meta.file_name, err.message);
                let _ = update_evidence_status(
                    pool,
                    meta.id,
                    EvidenceFileStatus::Error,
                    1,
                    0,
                    1,
                    &[warn.clone()],
                    Some(&err.message),
                )
                .await;
                total_rows_read += 1;
                total_rows_rejected += 1;
                summaries.push(FileParseSummary {
                    evidence_file_id: meta.id,
                    file_name: meta.file_name,
                    record_type: meta.confirmed_record_type,
                    sha256_hash: meta.sha256_hash,
                    rows_read: 1,
                    rows_imported: 0,
                    rows_duplicate: 0,
                    rows_rejected: 1,
                    warnings: vec![warn],
                    rejected_rows: vec![rej],
                    duration_ms: start.elapsed().as_millis() as u64,
                });
            }
        }

        processed_ids.push(meta.id);
        update_job_checkpoint(
            pool,
            job_id,
            &processed_ids,
            file_ids.len(),
            succeeded_files,
            failed_files,
        )
        .await?;
    }

    let final_status = if failed_files == 0 {
        "COMPLETED"
    } else if succeeded_files > 0 {
        "PARTIAL"
    } else {
        "FAILED"
    };

    sqlx::query(
        r#"
        UPDATE parse_jobs
        SET status = $2, processed_file_ids = $3, updated_at = NOW(), completed_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(job_id)
    .bind(final_status)
    .bind(&processed_ids)
    .execute(pool)
    .await?;

    sqlx::query("UPDATE cases SET last_activity_at = NOW(), updated_at = NOW() WHERE id = $1")
        .bind(case_id)
        .execute(pool)
        .await?;

    Ok(BatchParseResult {
        job_id,
        case_id,
        status: final_status.to_string(),
        summaries,
        total_rows_read,
        total_rows_imported,
        total_rows_rejected,
    })
}

async fn parse_and_persist_single_file(
    pool: &PgPool,
    case_id: Uuid,
    owner_user_id: Uuid,
    meta: &EvidenceRowMeta,
    start: Instant,
) -> AppResult<(FileParseSummary, bool)> {
    let path = Path::new(&meta.absolute_path);

    let (rows_read, rows_imported, rows_duplicate, rejected_rows, warnings) = match meta
        .confirmed_record_type
    {
        EvidenceRecordType::Cdr => {
            let parsed = parse_cdr_file(path)?;
            let mut tx = pool.begin().await?;
            clear_existing_file_records(&mut tx, meta.id).await?;
            let imported =
                bulk_insert_cdr_records(&mut tx, case_id, owner_user_id, meta.id, &parsed.records)
                    .await?;
            bulk_insert_rejections(&mut tx, case_id, meta.id, &parsed.rejected_rows).await?;
            tx.commit().await?;
            (
                parsed.rows_read,
                imported as i32,
                parsed.rows_duplicate,
                parsed.rejected_rows,
                parsed.warnings,
            )
        }
        EvidenceRecordType::Ipdr => {
            let parsed = parse_ipdr_file(path)?;
            let mut tx = pool.begin().await?;
            clear_existing_file_records(&mut tx, meta.id).await?;
            let imported =
                bulk_insert_ipdr_records(&mut tx, case_id, owner_user_id, meta.id, &parsed.records)
                    .await?;
            bulk_insert_rejections(&mut tx, case_id, meta.id, &parsed.rejected_rows).await?;
            tx.commit().await?;
            (
                parsed.rows_read,
                imported as i32,
                parsed.rows_duplicate,
                parsed.rejected_rows,
                parsed.warnings,
            )
        }
        EvidenceRecordType::Caf => {
            let parsed = parse_caf_file(path)?;
            let mut tx = pool.begin().await?;
            clear_existing_file_records(&mut tx, meta.id).await?;
            let imported =
                bulk_insert_caf_records(&mut tx, case_id, owner_user_id, meta.id, &parsed.records)
                    .await?;
            bulk_insert_rejections(&mut tx, case_id, meta.id, &parsed.rejected_rows).await?;
            tx.commit().await?;
            (
                parsed.rows_read,
                imported as i32,
                0,
                parsed.rejected_rows,
                parsed.warnings,
            )
        }
        EvidenceRecordType::BankStatement => {
            let parsed = parse_bank_file(path)?;
            let mut tx = pool.begin().await?;
            clear_existing_file_records(&mut tx, meta.id).await?;
            let imported = bulk_insert_bank_transactions(
                &mut tx,
                case_id,
                owner_user_id,
                meta.id,
                &parsed.records,
            )
            .await?;
            bulk_insert_rejections(&mut tx, case_id, meta.id, &parsed.rejected_rows).await?;
            tx.commit().await?;
            (
                parsed.rows_read,
                imported as i32,
                parsed.rows_duplicate,
                parsed.rejected_rows,
                parsed.warnings,
            )
        }
        EvidenceRecordType::Other => unreachable!("handled above"),
    };

    let rows_rejected = rejected_rows.len() as i32;
    let zero_import_with_rejections = rows_imported == 0 && rows_rejected > 0;
    let file_status = if zero_import_with_rejections {
        EvidenceFileStatus::Error
    } else {
        EvidenceFileStatus::Parsed
    };

    update_evidence_status(
        pool,
        meta.id,
        file_status,
        rows_read,
        rows_imported,
        rows_rejected,
        &warnings,
        if zero_import_with_rejections {
            warnings.first().map(String::as_str)
        } else {
            None
        },
    )
    .await?;

    let summary_rejections = if rejected_rows.len() > MAX_SUMMARY_REJECTIONS {
        rejected_rows[..MAX_SUMMARY_REJECTIONS].to_vec()
    } else {
        rejected_rows
    };

    Ok((
        FileParseSummary {
            evidence_file_id: meta.id,
            file_name: meta.file_name.clone(),
            record_type: meta.confirmed_record_type,
            sha256_hash: meta.sha256_hash.clone(),
            rows_read,
            rows_imported,
            rows_duplicate,
            rows_rejected,
            warnings,
            rejected_rows: summary_rejections,
            duration_ms: start.elapsed().as_millis() as u64,
        },
        zero_import_with_rejections,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn update_evidence_status(
    pool: &PgPool,
    evidence_file_id: Uuid,
    status: EvidenceFileStatus,
    rows_read: i32,
    rows_imported: i32,
    rows_rejected: i32,
    warnings: &[String],
    skip_reason: Option<&str>,
) -> AppResult<()> {
    let warnings_json = serde_json::to_value(warnings).unwrap_or_else(|_| serde_json::json!([]));
    sqlx::query(
        r#"
        UPDATE evidence_files
        SET status = $2,
            rows_read = $3,
            rows_imported = $4,
            rows_rejected = $5,
            warnings_json = $6,
            skip_reason = $7,
            last_parsed_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(evidence_file_id)
    .bind(status.as_db_str())
    .bind(rows_read)
    .bind(rows_imported)
    .bind(rows_rejected)
    .bind(&warnings_json)
    .bind(skip_reason)
    .execute(pool)
    .await?;
    Ok(())
}

async fn update_job_checkpoint(
    pool: &PgPool,
    job_id: Uuid,
    processed_ids: &[Uuid],
    total_files: usize,
    succeeded_files: usize,
    failed_files: usize,
) -> AppResult<()> {
    let checkpoint = serde_json::json!({
        "totalFiles": total_files,
        "completedFiles": succeeded_files,
        "failedFiles": failed_files,
        "processedCount": processed_ids.len(),
    });
    sqlx::query(
        r#"
        UPDATE parse_jobs
        SET processed_file_ids = $2, checkpoint_json = $3, updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(job_id)
    .bind(processed_ids)
    .bind(&checkpoint)
    .execute(pool)
    .await?;
    Ok(())
}
