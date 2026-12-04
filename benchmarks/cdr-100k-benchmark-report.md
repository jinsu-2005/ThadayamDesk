# ThadayamDesk — 100,000-Row CDR Release Benchmark Report

- **Branch:** `feat/parsers-correlation` (Agent 2: `parsers-intel`)
- **Benchmark Target:** `src-tauri/tests/parsers_benchmark.rs` (`bench_100k_cdr_release`)
- **Build Profile:** `--release` (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = true`)
- **Database:** Localhost PostgreSQL 17.12 (`127.0.0.1:5432`, database `app_wt_parsers`, UTF-8)
- **Measured Date:** `2026-12-04`

## Workstation Hardware & Software Environment

| Component | Specification |
| --- | --- |
| **CPU** | 12th Gen Intel(R) Core(TM) i5-12500H (12 physical cores / 16 logical processors, 2500 MHz base) |
| **System RAM** | 15.69 GB physical memory |
| **Operating System** | Microsoft Windows 11 Home Single Language (Build 26300) |
| **Rust Toolchain** | `rustc 1.100.0` / `cargo 1.100.0` (`x86_64-pc-windows-msvc` via `lld-link`) |
| **PostgreSQL** | PostgreSQL 17.12 (`x86_64-windows`, localhost `127.0.0.1` loopback only) |

## Dataset Profile (`generate_100k_cdr_csv`)

Generated strictly from synthetic Tamil Nadu Cyber Crime Wing test data (zero real citizen PII):

- **Format:** Reliance Jio-style CSV with 4 preamble metadata lines + 1 column header line (lines 1–5) + 100,000 data rows (lines 6–100,005).
- **File Size:** `12,063,723` bytes (`11.50 MB`)
- **CSV Generation Time:** `19 ms`
- **Total Data Rows Read:** `100,000`
- **Valid Rows Parsed & Imported:** `99,950` (including `500` exact duplicate tuples flagged `is_duplicate = true`)
- **Malformed Rows Rejected (Zero Silent Drops):** `50` (persisted into `parse_rejections` with exact 1-based line numbers and reasons)
- **Deduplicated Indicators Indexed (`case_indicators`):** `1,151` unique `(PHONE, IMEI)` records

## Recorded Performance Measurements

| Metric | Measured Value | Notes |
| --- | ---: | --- |
| **Pure Parse Time** (`parse_cdr_file`) | **299 ms** | Streaming CSV read + metadata skip + Indian MSISDN/IMEI/IMSI/CGI/IST timestamp normalization + in-file deduplication + rejection capture |
| **Parse Throughput** | **334,448 rows/sec** | `100,000` rows in `0.299 s` |
| **PostgreSQL Bulk-Insert Time** | **2,202 ms** | Chunked `UNNEST` (5,000 rows/batch) into `cdr_records` (`99,950` rows) + `case_indicators` (`1,151` rows) + `parse_rejections` (`50` rows) + `COMMIT` |
| **DB Insert Throughput** | **45,391 rows/sec** | `99,950` rows committed in `2.202 s` |
| **Staged Total Wall Time (Parse + DB Insert)** | **2,501 ms** (**2.50 s**) | `39,984 rows/sec` combined |
| **Full End-to-End Pipeline (`parse_selected_files`)** | **2,633 ms** (**2.63 s**) | Includes prior-row cleanup transaction, streaming CSV parse, bulk `UNNEST` insert, `parse_jobs` checkpoint updates, and `evidence_files` stats update |
| **Baseline RSS Before Parse** | **10.32 MB** | Process `WorkingSetSize` via Win32 `K32GetProcessMemoryInfo` |
| **RSS After 100k Parse** | **78.62 MB** | Peak `95.75 MB` |
| **RSS After DB Bulk Insert** | **82.84 MB** | Peak `95.75 MB` |
| **Peak Memory (`PeakWorkingSetSize`)** | **98.09 MB** | Across entire staged + end-to-end 100k run |
| **RSS After End-to-End Pipeline Drop** | **16.64 MB** | Clean memory release with no leaks |

## Reproduction Command

```powershell
. "d:\ThadayamDesk\scripts\env.ps1" -WorktreeName "wt-parsers-intel" -DatabaseName "app_wt_parsers" -CargoBuildJobs 2
Set-Location "d:\ThadayamDesk\.worktrees\wt-parsers-intel\src-tauri"
cargo test --release --test parsers_benchmark -- --ignored --nocapture
```

## Verification Summary

- All 100,000 data rows were accounted for with **zero silent drops** (`99,950` imported in `cdr_records` + `50` persisted in `parse_rejections` = `100,000`).
- Exact duplicate rows (`500`) were deterministically detected and flagged (`is_duplicate = true`).
- End-to-end 100k-row ingestion completes in **~2.63 seconds** with **< 100 MB peak working set**, comfortably meeting offline workstation responsiveness targets on a 16 GB RAM laptop.
