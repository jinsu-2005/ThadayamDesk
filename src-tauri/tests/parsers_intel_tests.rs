//! Integration tests for Agent 2 (`parsers-intel`) running against PostgreSQL `app_wt_parsers`.
//!
//! Covers:
//! - Jio/Airtel/Vi/BSNL CDR, DoT 2021 IPDR (IPv4/CGNAT/IPv6), CAF (CSV/XLSX/PDF),
//!   and Multi-Bank (SBI CSV, HDFC XLSX, ICICI PDF) parsers
//! - Missing columns, unexpected headers, duplicates, malformed timestamps/amounts -> zero silent drops
//! - Fault-isolated batch parsing pipeline & resumable checkpoints
//! - Row/page-level provenance inspection (`inspect_source_record`) & case isolation
//! - Deterministic pattern detection (all 7 categories + mandatory FR-8.6 disclaimer)
//! - Suspect profile, top contacts, busiest days, IST time-window filtering (02:00–04:00 IST)
//! - Officer-isolated cross-case correlation (FR-2.4) with dual citations

use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tempfile::TempDir;
use thadayam_desk_lib::analysis::{
    build_suspect_activity_breakdown, build_suspect_profile, detect_case_patterns,
    find_cross_case_links, inspect_source_record, query_bank, query_caf, query_cdr, query_ipdr,
    BankQueryFilter, CafQueryFilter, CdrQueryFilter, IpdrQueryFilter, PATTERN_INDICATOR_DISCLAIMER,
};
use thadayam_desk_lib::contracts::{EvidenceFileFormat, EvidenceRecordType};
use thadayam_desk_lib::error::ErrorCode;
use thadayam_desk_lib::fixtures::{
    SyntheticCaseFixture, SYNTHETIC_ASSOCIATE_PHONE, SYNTHETIC_SHARED_PUBLIC_IP,
    SYNTHETIC_SUSPECT_ACCOUNT, SYNTHETIC_SUSPECT_IMEI, SYNTHETIC_SUSPECT_PHONE,
};
use thadayam_desk_lib::parsers::{
    parse_bank_file, parse_caf_file, parse_cdr_file, parse_ipdr_file, parse_selected_files,
};
use uuid::Uuid;

async fn connect_test_pool() -> PgPool {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/app_wt_parsers".to_string()
    });
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect to app_wt_parsers PostgreSQL");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations on app_wt_parsers");
    pool
}

fn sha256_and_size(path: &Path) -> (String, i64) {
    let mut f = File::open(path).expect("open evidence file read-only");
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0i64;
    loop {
        let n = f.read(&mut buf).expect("read evidence bytes");
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as i64;
    }
    (hex::encode(hasher.finalize()), total)
}

async fn create_test_io_user(pool: &PgPool, tag: &str) -> Uuid {
    let uid = Uuid::new_v4();
    let username = format!("io_test_{tag}_{}", &uid.to_string()[..8]);
    sqlx::query(
        r#"
        INSERT INTO users (id, username, full_name, badge_number, role, password_hash)
        VALUES ($1, $2, $3, 'TN-CCW-TEST', 'IO', '$2b$12$testplaceholderhashvalue000000000000000000000000000000')
        "#,
    )
    .bind(uid)
    .bind(&username)
    .bind(format!("Inspector {tag}"))
    .execute(pool)
    .await
    .expect("insert test IO user");
    uid
}

async fn create_test_case(
    pool: &PgPool,
    owner_user_id: Uuid,
    crime_number: &str,
    evidence_dir: &Path,
) -> Uuid {
    let case_id = Uuid::new_v4();
    let out_dir = evidence_dir.join("_system_output");
    sqlx::query(
        r#"
        INSERT INTO cases (
            id, owner_user_id, crime_number, incident_date,
            police_station, district, description, status,
            evidence_folder_path, output_folder_path
        )
        VALUES ($1, $2, $3, $4, 'CCB Cyber Crime PS', 'Chennai', 'Synthetic parser test case', 'IN_PROGRESS', $5, $6)
        "#,
    )
    .bind(case_id)
    .bind(owner_user_id)
    .bind(crime_number)
    .bind(NaiveDate::from_ymd_opt(2025, 11, 14).unwrap())
    .bind(evidence_dir.to_string_lossy().to_string())
    .bind(out_dir.to_string_lossy().to_string())
    .execute(pool)
    .await
    .expect("insert test case");
    case_id
}

async fn register_evidence_file(
    pool: &PgPool,
    case_id: Uuid,
    path: &Path,
    format: EvidenceFileFormat,
    record_type: EvidenceRecordType,
) -> (Uuid, String) {
    let ef_id = Uuid::new_v4();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    let (sha256, size_bytes) = sha256_and_size(path);

    sqlx::query(
        r#"
        INSERT INTO evidence_files (
            id, case_id, file_name, relative_path, absolute_path,
            file_size_bytes, sha256_hash, file_format,
            detected_record_type, confirmed_record_type, status
        )
        VALUES ($1, $2, $3, $3, $4, $5, $6, $7, $8, $8, 'READY')
        "#,
    )
    .bind(ef_id)
    .bind(case_id)
    .bind(&file_name)
    .bind(path.to_string_lossy().to_string())
    .bind(size_bytes)
    .bind(&sha256)
    .bind(format.as_db_str())
    .bind(record_type.as_db_str())
    .execute(pool)
    .await
    .expect("register evidence file");

    (ef_id, sha256)
}

async fn cleanup_user_and_cases(pool: &PgPool, user_id: Uuid) {
    let _ = sqlx::query("DELETE FROM cases WHERE owner_user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
}

#[test]
fn test_cdr_jio_airtel_vi_bsnl_parsing_and_zero_silent_drops() {
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    // 1. Jio CDR CSV (4 metadata lines -> header at row 5, data starts at row 6)
    let jio = parse_cdr_file(&fx.case_a.jio_cdr_csv).unwrap();
    assert_eq!(jio.detected_header_row, Some(5));
    assert_eq!(jio.rows_read, 24);
    assert_eq!(jio.records.len(), 21); // 20 unique + 1 duplicate
    assert_eq!(jio.rows_duplicate, 1);
    assert_eq!(jio.rejected_rows.len(), 3);
    assert_eq!(jio.records[0].source_row_number, 6);
    assert_eq!(jio.records[0].calling_number, SYNTHETIC_SUSPECT_PHONE);
    assert_eq!(
        jio.records[0].raw_calling_number,
        format!("+91 {SYNTHETIC_SUSPECT_PHONE}")
    );
    assert_eq!(jio.records[0].operator.as_deref(), Some("Jio"));
    assert!(jio.records.iter().any(|r| r.is_duplicate));
    assert!(jio.records.iter().any(|r| r.call_type == "CF"));
    assert!(jio
        .rejected_rows
        .iter()
        .any(|r| r.reason.contains("timestamp") || r.reason.contains("date")));
    assert!(jio
        .rejected_rows
        .iter()
        .any(|r| r.reason.contains("Negative duration")));
    assert!(jio
        .rejected_rows
        .iter()
        .any(|r| r.reason.contains("called party")));

    // 2. Airtel CDR XLSX (3 metadata rows -> header at row 4, data starts at row 5)
    let airtel = parse_cdr_file(&fx.case_a.airtel_cdr_xlsx).unwrap();
    assert_eq!(airtel.detected_header_row, Some(4));
    assert_eq!(airtel.rows_read, 4);
    assert_eq!(airtel.records.len(), 3); // 2 unique + 1 duplicate
    assert_eq!(airtel.rows_duplicate, 1);
    assert_eq!(airtel.rejected_rows.len(), 1);
    assert_eq!(airtel.records[0].source_row_number, 5);
    assert_eq!(airtel.records[0].calling_number, SYNTHETIC_ASSOCIATE_PHONE);
    assert_eq!(
        airtel.records[0].cell_id.as_deref(),
        Some("404-40-1200-44001")
    );
    assert_eq!(airtel.records[0].operator.as_deref(), Some("Airtel"));

    // 3. Vi / BSNL CDR CSV (landline, shortcode 1930, SMS sender ID, international, bad timestamp)
    let vi = parse_cdr_file(&fx.case_a.vi_bsnl_cdr_csv).unwrap();
    assert_eq!(vi.detected_header_row, Some(3));
    assert_eq!(vi.rows_read, 5);
    assert_eq!(vi.records.len(), 4);
    assert_eq!(vi.rejected_rows.len(), 1);
    assert_eq!(vi.records[0].called_number, "04428154321");
    assert_eq!(vi.records[1].called_number, "1930");
    assert_eq!(vi.records[2].calling_number, "VM-SBIUPI");
    assert_eq!(vi.records[2].call_type, "SMS_IN");
    assert_eq!(vi.records[3].called_number, "+14155550199");

    // 4. Unexpected headers -> zero silent drops
    let bad = parse_cdr_file(&fx.case_a.bad_headers_csv).unwrap();
    assert!(bad.detected_header_row.is_none());
    assert_eq!(bad.records.len(), 0);
    assert!(!bad.rejected_rows.is_empty());
    assert!(bad.rejected_rows[0]
        .reason
        .contains("Unexpected CDR headers"));

    // 5. Missing required column (partial header) -> zero silent drops
    let missing_col_path = tmp.path().join("missing_called_col.csv");
    std::fs::write(
        &missing_col_path,
        "Calling Party,Call Date,Duration(Sec)\n9840000101,14-11-2025,60\n9840000102,14-11-2025,45\n",
    )
    .unwrap();
    let missing = parse_cdr_file(&missing_col_path).unwrap();
    assert_eq!(missing.records.len(), 0);
    assert_eq!(missing.rejected_rows.len(), 2);
    assert!(missing.rejected_rows[0].reason.contains("called_number"));
}

#[test]
fn test_ipdr_dot_2021_all_nat_types_and_rejections() {
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    let out = parse_ipdr_file(&fx.case_a.dot_ipdr_csv).unwrap();
    assert_eq!(out.detected_header_row, Some(3));
    assert_eq!(out.rows_read, 7);
    assert_eq!(out.records.len(), 6); // 5 unique + 1 duplicate
    assert_eq!(out.rows_duplicate, 1);
    assert_eq!(out.rejected_rows.len(), 1);
    assert!(out.rejected_rows[0].reason.contains("source IP"));

    let nat_types: HashSet<&str> = out
        .records
        .iter()
        .filter_map(|r| r.nat_type.as_deref())
        .collect();
    assert!(nat_types.contains("IPV4_NO_NAT"));
    assert!(nat_types.contains("IPV4_CGNAT"));
    assert!(nat_types.contains("IPV6_NO_NAT"));
    assert!(nat_types.contains("IPV6_NAT"));

    // Verify KB -> Bytes conversion (512 KB == 524,288 bytes)
    assert_eq!(out.records[0].data_volume_bytes, Some(512 * 1024));
    assert_eq!(
        out.records[1].public_ip.as_deref(),
        Some(SYNTHETIC_SHARED_PUBLIC_IP)
    );
}

#[test]
fn test_caf_csv_xlsx_and_pdf_extraction() {
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    let caf_csv = parse_caf_file(&fx.case_a.caf_csv).unwrap();
    assert_eq!(caf_csv.rows_read, 3);
    assert_eq!(caf_csv.records.len(), 2);
    assert_eq!(caf_csv.rejected_rows.len(), 1);
    assert_eq!(caf_csv.records[0].source_row_or_page, "Row 3");
    assert_eq!(caf_csv.records[0].phone_number, SYNTHETIC_SUSPECT_PHONE);
    assert_eq!(
        caf_csv.records[0].subscriber_name.as_deref(),
        Some("Karthik Subramanian")
    );
    assert_eq!(
        caf_csv.records[0].imei_at_activation.as_deref(),
        Some(SYNTHETIC_SUSPECT_IMEI)
    );

    let caf_xlsx = parse_caf_file(&fx.case_a.caf_xlsx).unwrap();
    assert_eq!(caf_xlsx.records.len(), 1);
    assert_eq!(caf_xlsx.records[0].source_row_or_page, "Row 2");
    assert_eq!(caf_xlsx.records[0].phone_number, "9840000103");
    assert_eq!(
        caf_xlsx.records[0].subscriber_name.as_deref(),
        Some("Senthil Murugan")
    );

    let caf_pdf = parse_caf_file(&fx.case_a.caf_pdf).unwrap();
    assert_eq!(caf_pdf.records.len(), 1);
    assert_eq!(caf_pdf.rejected_rows.len(), 0);
    assert_eq!(caf_pdf.records[0].source_row_or_page, "Page 1");
    assert_eq!(caf_pdf.records[0].phone_number, SYNTHETIC_SUSPECT_PHONE);
    assert_eq!(
        caf_pdf.records[0].subscriber_name.as_deref(),
        Some("Karthik Subramanian")
    );
    assert_eq!(
        caf_pdf.records[0].sim_iccid.as_deref(),
        Some("8991869012345678901")
    );
    assert_eq!(
        caf_pdf.records[0].imei_at_activation.as_deref(),
        Some(SYNTHETIC_SUSPECT_IMEI)
    );
}

#[test]
fn test_bank_sbi_csv_hdfc_xlsx_icici_pdf_extraction() {
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    // SBI CSV (separate Debit/Credit + metadata sniffing)
    let sbi = parse_bank_file(&fx.case_a.sbi_bank_csv).unwrap();
    assert_eq!(sbi.rows_read, 6);
    assert_eq!(sbi.records.len(), 5); // 4 unique + 1 duplicate
    assert_eq!(sbi.rows_duplicate, 1);
    assert_eq!(sbi.rejected_rows.len(), 1);
    assert_eq!(
        sbi.records[0].bank_name.as_deref(),
        Some("State Bank of India")
    );
    assert_eq!(
        sbi.records[0].account_number.as_deref(),
        Some(SYNTHETIC_SUSPECT_ACCOUNT)
    );
    assert_eq!(sbi.records[0].credit_amount, Some(100_000.0));
    assert_eq!(sbi.records[0].mode.as_deref(), Some("UPI"));
    assert_eq!(
        sbi.records[0].counterparty.as_deref(),
        Some("9840000101@ybl")
    );
    assert_eq!(sbi.records[1].debit_amount, Some(85_000.0));
    assert_eq!(sbi.records[1].mode.as_deref(), Some("IMPS"));
    assert_eq!(sbi.records[3].debit_amount, Some(10_000.0));
    assert_eq!(sbi.records[3].mode.as_deref(), Some("ATM"));

    // HDFC XLSX (Amount + Dr/Cr indicator)
    let hdfc = parse_bank_file(&fx.case_a.hdfc_bank_xlsx).unwrap();
    assert_eq!(hdfc.rows_read, 3);
    assert_eq!(hdfc.records.len(), 2);
    assert_eq!(hdfc.rejected_rows.len(), 1);
    assert!(hdfc.rejected_rows[0].reason.contains("Dr/Cr"));
    assert_eq!(hdfc.records[0].bank_name.as_deref(), Some("HDFC Bank"));
    assert_eq!(hdfc.records[0].credit_amount, Some(85_000.0));
    assert_eq!(hdfc.records[1].debit_amount, Some(70_000.0));
    assert_eq!(
        hdfc.records[1].counterparty.as_deref(),
        Some("velu.agent@okaxis")
    );

    // ICICI PDF (text-layer lopdf)
    let icici = parse_bank_file(&fx.case_a.icici_bank_pdf).unwrap();
    assert_eq!(icici.records.len(), 2);
    assert_eq!(icici.rejected_rows.len(), 0);
    assert_eq!(icici.records[0].source_row_or_page, "Page 1");
    assert_eq!(icici.records[0].bank_name.as_deref(), Some("ICICI Bank"));
    assert_eq!(
        icici.records[0].account_number.as_deref(),
        Some("000901234567")
    );
    assert_eq!(icici.records[0].credit_amount, Some(20_000.0));
    assert_eq!(icici.records[1].debit_amount, Some(15_000.0));
    assert_eq!(icici.records[1].mode.as_deref(), Some("NEFT"));
}

#[tokio::test]
async fn test_pipeline_fault_isolation_provenance_patterns_profile_and_cross_case() {
    let pool = connect_test_pool().await;
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    let io_a = create_test_io_user(&pool, "chennai").await;
    let io_other = create_test_io_user(&pool, "madurai_other").await;

    let case_a =
        create_test_case(&pool, io_a, "Cr.No. 42/2025 (CCB-Chennai)", &fx.case_a_dir).await;
    let case_b = create_test_case(
        &pool,
        io_a,
        "Cr.No. 88/2025 (Cyber-Coimbatore)",
        &fx.case_b_dir,
    )
    .await;
    let case_other = create_test_case(
        &pool,
        io_other,
        "Cr.No. 99/2025 (Other-Officer)",
        &fx.case_b_dir,
    )
    .await;

    // Register all Case A evidence files (including bad_headers_case_a.csv + an unsupported dummy file)
    let unsupported_path = fx.case_a_dir.join("raw_dump.bin");
    std::fs::write(&unsupported_path, b"BINARY_UNSUPPORTED_PAYLOAD").unwrap();

    let (ef_jio, sha_jio) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.jio_cdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_airtel, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.airtel_cdr_xlsx,
        EvidenceFileFormat::Xlsx,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_vi, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.vi_bsnl_cdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_ipdr, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.dot_ipdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Ipdr,
    )
    .await;
    let (ef_caf_csv, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.caf_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Caf,
    )
    .await;
    let (ef_caf_xlsx, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.caf_xlsx,
        EvidenceFileFormat::Xlsx,
        EvidenceRecordType::Caf,
    )
    .await;
    let (ef_caf_pdf, sha_caf_pdf) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.caf_pdf,
        EvidenceFileFormat::PdfNative,
        EvidenceRecordType::Caf,
    )
    .await;
    let (ef_sbi, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.sbi_bank_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::BankStatement,
    )
    .await;
    let (ef_hdfc, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.hdfc_bank_xlsx,
        EvidenceFileFormat::Xlsx,
        EvidenceRecordType::BankStatement,
    )
    .await;
    let (ef_icici, sha_icici) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.icici_bank_pdf,
        EvidenceFileFormat::PdfNative,
        EvidenceRecordType::BankStatement,
    )
    .await;
    let (ef_bad, _) = register_evidence_file(
        &pool,
        case_a,
        &fx.case_a.bad_headers_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_unsup, _) = register_evidence_file(
        &pool,
        case_a,
        &unsupported_path,
        EvidenceFileFormat::Unsupported,
        EvidenceRecordType::Other,
    )
    .await;

    let case_a_files = vec![
        ef_bad, // intentionally first to verify bad file NEVER stops subsequent files!
        ef_unsup,
        ef_jio,
        ef_airtel,
        ef_vi,
        ef_ipdr,
        ef_caf_csv,
        ef_caf_xlsx,
        ef_caf_pdf,
        ef_sbi,
        ef_hdfc,
        ef_icici,
    ];

    let batch_a = parse_selected_files(&pool, case_a, io_a, &case_a_files)
        .await
        .expect("parse Case A batch");

    assert_eq!(batch_a.status, "PARTIAL");
    assert_eq!(batch_a.summaries.len(), case_a_files.len());
    assert!(batch_a.total_rows_imported > 40);
    assert!(batch_a.total_rows_rejected >= 8); // rejections across bad_headers + Jio + Airtel + Vi + IPDR + CAF + SBI + HDFC

    // Verify parse_rejections persisted in DB (zero silent drops!)
    let db_rejections: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM parse_rejections WHERE case_id = $1")
            .bind(case_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_rejections, batch_a.total_rows_rejected as i64);

    // Verify parse_jobs checkpoint recorded all processed files
    let processed_count: i32 = sqlx::query_scalar(
        "SELECT COALESCE(array_length(processed_file_ids, 1), 0) FROM parse_jobs WHERE id = $1",
    )
    .bind(batch_a.job_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(processed_count as usize, case_a_files.len());

    // Verify paginated queries
    let cdr_cf = query_cdr(
        &pool,
        case_a,
        &CdrQueryFilter {
            call_type: Some("CF".to_string()),
            include_duplicates: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(cdr_cf.total, 2);

    let cdr_night = query_cdr(
        &pool,
        case_a,
        &CdrQueryFilter {
            night_only: Some(true),
            include_duplicates: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(cdr_night.total >= 4);

    let ipdr_q = query_ipdr(
        &pool,
        case_a,
        &IpdrQueryFilter {
            ip_filter: Some(SYNTHETIC_SHARED_PUBLIC_IP.to_string()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(ipdr_q.total >= 2);

    let caf_q = query_caf(
        &pool,
        case_a,
        &CafQueryFilter {
            query: Some("Karthik".to_string()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(caf_q.total, 2); // CSV + PDF

    let bank_q = query_bank(
        &pool,
        case_a,
        &BankQueryFilter {
            mode: Some("UPI".to_string()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(bank_q.total >= 3);

    // Verify row-level & page-level provenance inspection (`inspect_source_record`)
    let jio_cdr_row = query_cdr(
        &pool,
        case_a,
        &CdrQueryFilter {
            phone_filter: Some(SYNTHETIC_SUSPECT_PHONE.to_string()),
            limit: Some(50),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .rows
    .into_iter()
    .find(|r| r.evidence_file_id == ef_jio && r.source_row_number == 6)
    .expect("find Jio row 6");

    let insp_cdr = inspect_source_record(&pool, case_a, "cdr_records", jio_cdr_row.id)
        .await
        .expect("inspect Jio CDR row 6");
    assert_eq!(insp_cdr.citation.file_name, "jio_cdr_case_a.csv");
    assert_eq!(insp_cdr.citation.sha256_hash, sha_jio);
    assert_eq!(insp_cdr.citation.location, "Row 6");
    assert_eq!(insp_cdr.raw_fields["sourceRowNumber"], 6);
    assert!(!insp_cdr.neighboring_row_summary.is_empty());

    // PDF CAF provenance inspection
    let pdf_caf = caf_q
        .rows
        .iter()
        .find(|r| r.evidence_file_id == ef_caf_pdf)
        .expect("find PDF CAF");
    let insp_caf = inspect_source_record(&pool, case_a, "caf_records", pdf_caf.id)
        .await
        .expect("inspect PDF CAF");
    assert_eq!(insp_caf.citation.location, "Page 1");
    assert_eq!(insp_caf.citation.sha256_hash, sha_caf_pdf);

    // PDF Bank provenance inspection
    let pdf_bank = bank_q
        .rows
        .iter()
        .find(|r| r.evidence_file_id == ef_icici)
        .expect("find ICICI PDF txn");
    let insp_bank = inspect_source_record(&pool, case_a, "bank_transactions", pdf_bank.id)
        .await
        .expect("inspect ICICI PDF txn");
    assert_eq!(insp_bank.citation.location, "Page 1");
    assert_eq!(insp_bank.citation.sha256_hash, sha_icici);

    // Cross-case isolation check on inspect_source_record
    let cross_err = inspect_source_record(&pool, case_b, "cdr_records", jio_cdr_row.id)
        .await
        .expect_err("must reject cross-case direct inspection");
    assert_eq!(cross_err.code, ErrorCode::NotFound);

    // Verify deterministic Pattern Detection (FR-8.3, FR-8.4, FR-8.5, FR-8.6)
    let patterns = detect_case_patterns(&pool, case_a, Some(30))
        .await
        .expect("detect patterns on Case A");

    let categories: HashSet<&str> = patterns.iter().map(|p| p.category.as_str()).collect();
    assert!(
        categories.contains("CALL_FORWARDING"),
        "missing CALL_FORWARDING: {categories:?}"
    );
    assert!(
        categories.contains("NIGHT_ACTIVITY"),
        "missing NIGHT_ACTIVITY: {categories:?}"
    );
    assert!(
        categories.contains("ACTIVITY_SPIKE"),
        "missing ACTIVITY_SPIKE: {categories:?}"
    );
    assert!(
        categories.contains("CALL_BANK_CORRELATION"),
        "missing CALL_BANK_CORRELATION: {categories:?}"
    );
    assert!(
        categories.contains("IPDR_CROSS_MATCH"),
        "missing IPDR_CROSS_MATCH: {categories:?}"
    );
    assert!(
        categories.contains("RAPID_CREDIT_DEBIT"),
        "missing RAPID_CREDIT_DEBIT: {categories:?}"
    );
    assert!(
        categories.contains("ROUND_AMOUNT_TRANSFER"),
        "missing ROUND_AMOUNT_TRANSFER: {categories:?}"
    );

    for pat in &patterns {
        assert_eq!(
            pat.disclaimer, PATTERN_INDICATOR_DISCLAIMER,
            "FR-8.6 disclaimer mismatch on {}",
            pat.id
        );
        assert!(!pat.citations.is_empty(), "empty citations on {}", pat.id);
        assert!(
            !pat.title_ta.is_empty(),
            "missing Tamil title on {}",
            pat.id
        );
        assert!(
            !pat.description_ta.is_empty(),
            "missing Tamil desc on {}",
            pat.id
        );
        for cit in &pat.citations {
            assert_eq!(cit.sha256_hash.len(), 64);
            assert!(!cit.location.is_empty());
        }
    }

    // Verify CALL_BANK_CORRELATION carries both bank and CDR citations
    let cb_pat = patterns
        .iter()
        .find(|p| p.category == "CALL_BANK_CORRELATION")
        .unwrap();
    assert!(cb_pat
        .citations
        .iter()
        .any(|c| c.record_table == "bank_transactions"));
    assert!(cb_pat
        .citations
        .iter()
        .any(|c| c.record_table == "cdr_records"));

    // Ingest Case B (same officer) and Case Other (different officer) for FR-2.4 Cross-Case tests
    let (ef_b_cdr, _) = register_evidence_file(
        &pool,
        case_b,
        &fx.case_b.jio_cdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_b_ipdr, _) = register_evidence_file(
        &pool,
        case_b,
        &fx.case_b.dot_ipdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Ipdr,
    )
    .await;
    let (ef_b_bank, _) = register_evidence_file(
        &pool,
        case_b,
        &fx.case_b.sbi_bank_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::BankStatement,
    )
    .await;
    let batch_b = parse_selected_files(&pool, case_b, io_a, &[ef_b_cdr, ef_b_ipdr, ef_b_bank])
        .await
        .expect("parse Case B");
    assert_eq!(batch_b.status, "COMPLETED");

    let (ef_o_cdr, _) = register_evidence_file(
        &pool,
        case_other,
        &fx.case_b.jio_cdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    parse_selected_files(&pool, case_other, io_other, &[ef_o_cdr])
        .await
        .expect("parse Case Other");

    let links = find_cross_case_links(&pool, io_a, case_a)
        .await
        .expect("find cross-case links");
    assert!(!links.is_empty());

    // Must match PHONE, IMEI, IP, BANK_ACCOUNT between Case A and Case B ONLY
    assert!(
        links.iter().all(|m| m.matched_case_id == case_b),
        "other officer's case leaked!"
    );
    assert!(links
        .iter()
        .any(|m| m.indicator_type == "PHONE" && m.normalized_value == SYNTHETIC_SUSPECT_PHONE));
    assert!(links
        .iter()
        .any(|m| m.indicator_type == "IMEI" && m.normalized_value == SYNTHETIC_SUSPECT_IMEI));
    assert!(links
        .iter()
        .any(|m| m.indicator_type == "IP" && m.normalized_value == SYNTHETIC_SHARED_PUBLIC_IP));
    assert!(links
        .iter()
        .any(|m| m.indicator_type == "BANK_ACCOUNT"
            && m.normalized_value == SYNTHETIC_SUSPECT_ACCOUNT));

    for m in &links {
        assert!(!m.source_citation.is_cross_case);
        assert!(m.matched_citation.is_cross_case);
        assert_eq!(m.source_citation.sha256_hash.len(), 64);
        assert_eq!(m.matched_citation.sha256_hash.len(), 64);
        assert!(!m.source_citation.snippet.is_empty());
        assert!(!m.matched_citation.snippet.is_empty());
    }

    // Verify Suspect Profile & Activity Breakdown (FR-8.1, FR-8.2)
    let profile = build_suspect_profile(
        &pool,
        case_a,
        io_a,
        &format!("+91-{SYNTHETIC_SUSPECT_PHONE}"),
    )
    .await
    .expect("build suspect profile");
    assert_eq!(profile.phone_number, SYNTHETIC_SUSPECT_PHONE);
    assert!(profile.total_cdr_count >= 20);
    assert!(profile.total_ipdr_count >= 4);
    assert!(profile.unique_contacts >= 5);
    assert!(profile.repeat_contacts >= 2);
    assert_eq!(
        profile.top_contacts[0].phone_number,
        SYNTHETIC_ASSOCIATE_PHONE
    );
    assert!(!profile.top_contacts[0].citations.is_empty());
    assert_eq!(profile.caf_records.len(), 2);
    assert!(!profile.linked_bank_transactions.is_empty());
    assert!(!profile.indicators.is_empty());
    assert!(!profile.cross_case_matches.is_empty());

    let breakdown =
        build_suspect_activity_breakdown(&pool, case_a, SYNTHETIC_SUSPECT_PHONE, Some((2, 4)))
            .await
            .expect("build suspect activity breakdown");
    assert_eq!(breakdown.busiest_days[0].date_ist, "2025-11-14");
    assert!(breakdown.busiest_days[0].call_count >= 10);
    assert!(breakdown
        .daily_first_last
        .iter()
        .all(|d| d.first_call_at <= d.last_call_at));
    assert_eq!(breakdown.time_window_calls.len(), 3); // 02:15, 02:45, 03:20 IST on 14-11-2025
    assert_eq!(breakdown.time_window_citations.len(), 3);

    // Clean up test data
    cleanup_user_and_cases(&pool, io_a).await;
    cleanup_user_and_cases(&pool, io_other).await;
}

#[tokio::test]
async fn test_reparse_idempotency_and_configurable_call_bank_window() {
    let pool = connect_test_pool().await;
    let tmp = TempDir::new().unwrap();
    let fx = SyntheticCaseFixture::generate_into(tmp.path()).unwrap();

    let io_id = create_test_io_user(&pool, "idempotent").await;
    let case_id = create_test_case(
        &pool,
        io_id,
        "Cr.No. 101/2025 (Idempotency)",
        &fx.case_a_dir,
    )
    .await;

    let (ef_jio, _) = register_evidence_file(
        &pool,
        case_id,
        &fx.case_a.jio_cdr_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::Cdr,
    )
    .await;
    let (ef_sbi, _) = register_evidence_file(
        &pool,
        case_id,
        &fx.case_a.sbi_bank_csv,
        EvidenceFileFormat::Csv,
        EvidenceRecordType::BankStatement,
    )
    .await;

    // Parse once
    let first = parse_selected_files(&pool, case_id, io_id, &[ef_jio, ef_sbi])
        .await
        .expect("first parse");
    assert_eq!(first.status, "COMPLETED");

    let count_after_first: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM cdr_records WHERE case_id = $1")
            .bind(case_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let ind_after_first: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM case_indicators WHERE case_id = $1")
            .bind(case_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    // Parse exact same files a second time -> must replace cleanly without doubling rows!
    let second = parse_selected_files(&pool, case_id, io_id, &[ef_jio, ef_sbi])
        .await
        .expect("second re-parse");
    assert_eq!(second.status, "COMPLETED");

    let count_after_second: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM cdr_records WHERE case_id = $1")
            .bind(case_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let ind_after_second: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM case_indicators WHERE case_id = $1")
            .bind(case_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(count_after_first, count_after_second);
    assert_eq!(ind_after_first, ind_after_second);

    // Configurable call-bank window: 30-min matches SBI 14:25 (call at 14:15 -> 10m diff) & 14:37 (call at 14:32 -> 5m diff);
    // narrow 2-min window should find zero call-bank correlations!
    let wide = detect_case_patterns(&pool, case_id, Some(30))
        .await
        .unwrap();
    assert!(wide.iter().any(|p| p.category == "CALL_BANK_CORRELATION"));

    let narrow = detect_case_patterns(&pool, case_id, Some(2)).await.unwrap();
    assert!(!narrow.iter().any(|p| p.category == "CALL_BANK_CORRELATION"));

    cleanup_user_and_cases(&pool, io_id).await;
}

#[test]
fn test_excel_serial_dates_and_top_level_malformed_bank_pdf_handling() {
    let tmp = TempDir::new().unwrap();
    let cdr_path = tmp.path().join("excel_serial_cdr.csv");
    // 45976 = 2025-11-15 in Excel 1900 date system; 0.6041666667 = 14:30:00 IST
    std::fs::write(
        &cdr_path,
        "Calling Party,Called Party,Call Date,Call Time,Duration(Sec),Call Type\n\
         9840000101,9840000102,45976,0.6041666667,00:02:25,OUT\n\
         9840000101,9840000103,45976.1041666667,,90,IN\n",
    )
    .unwrap();

    let parsed = parse_cdr_file(&cdr_path).unwrap();
    assert_eq!(parsed.records.len(), 2);
    assert_eq!(parsed.rejected_rows.len(), 0);
    assert_eq!(parsed.records[0].duration_seconds, 145);

    // Malformed non-PDF bytes passed to parse_caf_file must return explicit ParseError
    let corrupt_pdf = tmp.path().join("corrupt.pdf");
    std::fs::write(&corrupt_pdf, b"NOT_A_VALID_PDF_FILE").unwrap();
    let err = parse_caf_file(&corrupt_pdf).expect_err("corrupt PDF must fail explicitly");
    assert_eq!(err.code, ErrorCode::ParseError);
}
