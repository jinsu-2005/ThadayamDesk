//! Mandatory 100,000-Row CDR Release-Mode Benchmark.
//!
//! Run in release mode:
//!   cargo test --release --test parsers_benchmark -- --ignored --nocapture

use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;
use tempfile::TempDir;
use thadayam_desk_lib::contracts::{EvidenceFileFormat, EvidenceRecordType};
use thadayam_desk_lib::fixtures::generate_100k_cdr_csv;
use thadayam_desk_lib::parsers::{
    bulk_insert_cdr_records, bulk_insert_rejections, parse_cdr_file, parse_selected_files,
};
use uuid::Uuid;

#[cfg(windows)]
#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn K32GetProcessMemoryInfo(
        process: *mut std::ffi::c_void,
        ppsmem_counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
}

#[cfg(windows)]
fn current_memory_mb() -> (f64, f64) {
    unsafe {
        let mut pmc = std::mem::zeroed::<ProcessMemoryCounters>();
        pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            let rss_mb = pmc.working_set_size as f64 / (1024.0 * 1024.0);
            let peak_mb = pmc.peak_working_set_size as f64 / (1024.0 * 1024.0);
            return (rss_mb, peak_mb);
        }
    }
    (0.0, 0.0)
}

#[cfg(not(windows))]
fn current_memory_mb() -> (f64, f64) {
    (0.0, 0.0)
}

async fn connect_bench_pool() -> PgPool {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/app_wt_parsers".to_string()
    });
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect to app_wt_parsers");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    pool
}

fn sha256_and_size(path: &Path) -> (String, i64) {
    let mut f = File::open(path).expect("open file");
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0i64;
    loop {
        let n = f.read(&mut buf).expect("read");
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as i64;
    }
    (hex::encode(hasher.finalize()), total)
}

#[tokio::test]
#[ignore = "Release-mode 100k CDR benchmark; run with `cargo test --release --test parsers_benchmark -- --ignored --nocapture`"]
async fn bench_100k_cdr_release() {
    let pool = connect_bench_pool().await;
    let tmp = TempDir::new().unwrap();
    let csv_path = tmp.path().join("jio_cdr_100k_benchmark.csv");

    let t_gen = Instant::now();
    let meta = generate_100k_cdr_csv(&csv_path).expect("generate 100k CDR CSV");
    let gen_ms = t_gen.elapsed().as_millis() as u64;
    let (sha256, file_size_bytes) = sha256_and_size(&csv_path);

    let (rss_before_mb, peak_before_mb) = current_memory_mb();

    // Stage 1: Pure CSV parsing + normalization + dedup + rejection detection
    let t_parse = Instant::now();
    let parsed = parse_cdr_file(&csv_path).expect("parse 100k CDR CSV");
    let parse_ms = t_parse.elapsed().as_millis() as u64;
    let (rss_after_parse_mb, peak_after_parse_mb) = current_memory_mb();

    assert_eq!(parsed.rows_read as usize, meta.total_data_rows);
    assert_eq!(parsed.records.len(), meta.expected_valid_rows);
    assert_eq!(parsed.rows_duplicate as usize, meta.expected_duplicate_rows);
    assert_eq!(parsed.rejected_rows.len(), meta.expected_rejected_rows);

    // Seed isolated benchmark user, case, and evidence_file
    let uid = Uuid::new_v4();
    let case_id = Uuid::new_v4();
    let ef_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO users (id, username, full_name, role, password_hash)
        VALUES ($1, $2, 'Benchmark IO', 'IO', '$2b$12$benchplaceholderhashvalue00000000000000000000000000000')
        "#,
    )
    .bind(uid)
    .bind(format!("io_bench_{}", &uid.to_string()[..8]))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO cases (
            id, owner_user_id, crime_number, incident_date,
            police_station, district, description, status,
            evidence_folder_path, output_folder_path
        )
        VALUES ($1, $2, $3, $4, 'Benchmark PS', 'Chennai', '100k CDR Release Benchmark', 'IN_PROGRESS', $5, $6)
        "#,
    )
    .bind(case_id)
    .bind(uid)
    .bind(format!("BENCH-100K-{}", &case_id.to_string()[..8]))
    .bind(NaiveDate::from_ymd_opt(2025, 11, 16).unwrap())
    .bind(tmp.path().to_string_lossy().to_string())
    .bind(tmp.path().join("_out").to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO evidence_files (
            id, case_id, file_name, relative_path, absolute_path,
            file_size_bytes, sha256_hash, file_format,
            detected_record_type, confirmed_record_type, status
        )
        VALUES ($1, $2, 'jio_cdr_100k_benchmark.csv', 'jio_cdr_100k_benchmark.csv', $3, $4, $5, $6, $7, $7, 'READY')
        "#,
    )
    .bind(ef_id)
    .bind(case_id)
    .bind(csv_path.to_string_lossy().to_string())
    .bind(file_size_bytes)
    .bind(&sha256)
    .bind(EvidenceFileFormat::Csv.as_db_str())
    .bind(EvidenceRecordType::Cdr.as_db_str())
    .execute(&pool)
    .await
    .unwrap();

    // Stage 2: Pure PostgreSQL bulk-insert time (CDR UNNEST + indicators + rejections + commit)
    let t_insert = Instant::now();
    let mut tx = pool.begin().await.unwrap();
    let inserted = bulk_insert_cdr_records(&mut tx, case_id, uid, ef_id, &parsed.records)
        .await
        .expect("bulk insert 100k CDR records");
    bulk_insert_rejections(&mut tx, case_id, ef_id, &parsed.rejected_rows)
        .await
        .expect("bulk insert rejections");
    tx.commit().await.unwrap();
    let db_insert_ms = t_insert.elapsed().as_millis() as u64;
    let (rss_after_insert_mb, peak_after_insert_mb) = current_memory_mb();

    assert_eq!(inserted, meta.expected_valid_rows);

    let db_cdr_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM cdr_records WHERE evidence_file_id = $1")
            .bind(ef_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let db_rej_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM parse_rejections WHERE evidence_file_id = $1",
    )
    .bind(ef_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let db_ind_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM case_indicators WHERE evidence_file_id = $1",
    )
    .bind(ef_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(db_cdr_count as usize, meta.expected_valid_rows);
    assert_eq!(db_rej_count as usize, meta.expected_rejected_rows);
    assert!(db_ind_count > 0);

    // Stage 3: Full end-to-end `parse_selected_files` pipeline wall time (re-parse with cleanup + parse + bulk insert + checkpoints)
    drop(parsed);
    let t_e2e = Instant::now();
    let batch = parse_selected_files(&pool, case_id, uid, &[ef_id])
        .await
        .expect("full pipeline 100k parse");
    let e2e_total_ms = t_e2e.elapsed().as_millis() as u64;
    let (rss_after_e2e_mb, peak_after_e2e_mb) = current_memory_mb();

    assert_eq!(batch.status, "COMPLETED");
    assert_eq!(batch.total_rows_read as usize, meta.total_data_rows);
    assert_eq!(batch.total_rows_imported as usize, meta.expected_valid_rows);
    assert_eq!(
        batch.total_rows_rejected as usize,
        meta.expected_rejected_rows
    );

    let stage_total_ms = parse_ms + db_insert_ms;
    let parse_rows_per_sec = (meta.total_data_rows as f64) / ((parse_ms.max(1) as f64) / 1000.0);
    let insert_rows_per_sec =
        (meta.expected_valid_rows as f64) / ((db_insert_ms.max(1) as f64) / 1000.0);
    let total_rows_per_sec =
        (meta.total_data_rows as f64) / ((stage_total_ms.max(1) as f64) / 1000.0);

    println!("=== 100K CDR RELEASE BENCHMARK RESULTS ===");
    println!("file_size_bytes: {}", file_size_bytes);
    println!(
        "file_size_mb: {:.2}",
        file_size_bytes as f64 / (1024.0 * 1024.0)
    );
    println!("csv_generation_ms: {}", gen_ms);
    println!("rows_read: {}", meta.total_data_rows);
    println!("rows_parsed_imported: {}", meta.expected_valid_rows);
    println!("rows_duplicate_flagged: {}", meta.expected_duplicate_rows);
    println!("rows_rejected: {}", meta.expected_rejected_rows);
    println!("case_indicators_indexed: {}", db_ind_count);
    println!("parse_time_ms: {}", parse_ms);
    println!("parse_throughput_rows_per_sec: {:.0}", parse_rows_per_sec);
    println!("db_bulk_insert_time_ms: {}", db_insert_ms);
    println!(
        "db_insert_throughput_rows_per_sec: {:.0}",
        insert_rows_per_sec
    );
    println!("staged_total_wall_time_ms: {}", stage_total_ms);
    println!("staged_throughput_rows_per_sec: {:.0}", total_rows_per_sec);
    println!("e2e_pipeline_wall_time_ms: {}", e2e_total_ms);
    println!("rss_before_mb: {:.2}", rss_before_mb);
    println!("peak_before_mb: {:.2}", peak_before_mb);
    println!("rss_after_parse_mb: {:.2}", rss_after_parse_mb);
    println!("peak_after_parse_mb: {:.2}", peak_after_parse_mb);
    println!("rss_after_insert_mb: {:.2}", rss_after_insert_mb);
    println!("peak_after_insert_mb: {:.2}", peak_after_insert_mb);
    println!("rss_after_e2e_mb: {:.2}", rss_after_e2e_mb);
    println!("peak_working_set_mb: {:.2}", peak_after_e2e_mb);
    println!("==========================================");

    // Clean up benchmark case & user
    let _ = sqlx::query("DELETE FROM cases WHERE id = $1")
        .bind(case_id)
        .execute(&pool)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(uid)
        .execute(&pool)
        .await;
}
