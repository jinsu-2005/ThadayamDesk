# ThadayamDesk — Architecture & PostgreSQL Database Documentation

## 1. System Overview

**ThadayamDesk** is a 100% offline-at-runtime cross-platform desktop application built for Investigating Officers (IO) and Administrators of the Tamil Nadu Police Cyber Crime Wing.

| Layer | Technology | Responsibility |
|---|---|---|
| **Desktop Shell** | Tauri v2 (`src-tauri/`) | Native window management (Windows 11 WebView2 / Linux WebKitGTK 4.1), strict offline CSP, least-privilege capabilities (`main` window only), native folder picker (`tauri-plugin-dialog`) |
| **Frontend UI** | React 19 + TypeScript + Vite (`src/`) | Three-pane investigator workbench (Autopsy/Magnet AXIOM/C5 CDR Analyzer pattern), Administrator Console, Light/Dark OS-synced themes, plain English & தமிழ் (`Noto Sans`, `Noto Sans Tamil`, `JetBrains Mono` bundled locally), dual-mode IPC client (`src/api/client.ts`) |
| **Core Backend** | Rust + Tokio + SQLx (`src-tauri/src/`) | All 38 locked Tauri IPC commands (`commands.rs`), bcrypt auth & 30-min inactivity lock (`auth/`), backend RBAC (`auth/rbac.rs`), read-only SHA-256 evidence scanning (`integrity/`, `evidence/`), append-only tamper-evident audit trail (`audit/`), anonymised export (`audit/anonymise.rs`) |
| **Forensic Parsers & Intel** | Rust (`parsers/`, `analysis/`, `fixtures/`) | Jio/Airtel/Vi/BSNL CDR (CSV/XLSX/XLS), DoT 2021 IPDR (IPv4/IPv6/CGNAT), CAF (CSV/XLSX/PDF), multi-bank statements (SBI/HDFC/ICICI CSV/XLSX/PDF), non-silent rejections, batched PostgreSQL `UNNEST` ingestion, deterministic suspect profiles, pattern indicators (FR-8.6), and same-officer cross-case link matching (FR-2.4) |
| **Local AI & Documents** | Rust (`llm/`, `templates/`, `documents/`) | Pluggable `LlmService` trait (`MockLlmProvider` for Phases 0–4 + loopback-only `OllamaLlmProvider` ready for `bonsai-2:9b` in Phase 5), bilingual prompting & guardrails, case-isolated chat memory & auto-summarization, reusable templates, pure-Rust DOCX (`zip`), PDF (`lopdf`), and TXT versioned document generation |
| **Database** | Local PostgreSQL 17 (`127.0.0.1:5432`) | 18 normalized tables with row-level provenance foreign keys, composite forensic indexes, and DB-layer `BEFORE UPDATE OR DELETE` append-only enforcement on `audit_logs` |

## 2. Locked Contracts (`shared/contracts/`)

All cross-boundary interfaces are locked in `shared/contracts/` and mirrored in `src-tauri/src/contracts.rs`:
1. `01-database-schema.sql` — 18 PostgreSQL tables, indexes, and append-only audit trigger
2. `ipc.ts` — 38 typed Tauri v2 IPC commands with explicit role assignments
3. `rbac.ts` — `IO` vs `ADMIN` permission sets (`ADMIN` strictly forbidden from chat, parse, case, and document operations per FR-1.3)
4. `cases.ts` — Case metadata, evidence file inventory, format/record enums, SHA-256 verification payloads
5. `records.ts` & `schemas/records.schema.json` — CDR, IPDR, CAF, Bank transaction records, rejected rows, suspect profiles, pattern indicators, cross-case links
6. `records.ts` (`SourceCitation`, `SourceInspectionPayload`) — Exact `[File, Row/Page]` provenance format
7. `audit.ts` — Append-only hash-chained audit events and CSV/JSON/anonymised export contracts
8. `llm.ts` — Bilingual `LlmService`, 11 read-only tool definitions, streaming events, and model release registry
9. `documents.ts` — Reusable templates, missing-fields prompts, versioned DOCX/PDF/TXT generation contracts
10. `errors.ts` — Structured `AppError` codes, validation rules, and exact FR-4.3 / FR-10.2 disclaimer constants

## 3. PostgreSQL Schema Summary (`src-tauri/migrations/0001_initial_schema.sql`)

- **Access & Auth:** `users`, `sessions`
- **Case & Evidence Intake:** `cases`, `evidence_files`, `parse_jobs`, `parse_rejections`
- **Structured Forensic Records (Row/Page Provenance):** `cdr_records`, `ipdr_records`, `caf_records`, `bank_transactions`, `ocr_extracts`
- **Cross-Case Link Index:** `case_indicators` (indexed on `(owner_user_id, indicator_type, normalized_value)`)
- **Case-Isolated Conversational Memory:** `chat_messages`, `chat_summaries` (strictly partitioned by `case_id`)
- **Templates, Documents & Models:** `document_templates`, `generated_documents`, `model_releases`
- **Tamper-Evident Audit Trail:** `audit_logs` protected by `trg_audit_logs_no_update_delete` (`BEFORE UPDATE OR DELETE` raising `FR-13.2 violation`) and a serialized SHA-256 `prev_entry_hash -> entry_hash` chain.

## 4. High-Volume Ingestion Performance

Measured in `--release` mode on `Intel Core i5-12500H / 16 GB RAM / Windows 11` against local PostgreSQL 17.12 (`benchmarks/cdr-100k-benchmark-report.md`):
- **Dataset:** 100,000 CDR rows (11.50 MB CSV; 99,950 valid including 500 flagged duplicates + 50 rejected rows + 1,151 unique cross-case indicators)
- **Pure CSV Parsing:** `299 ms` (`334,448 rows/sec`)
- **PostgreSQL `UNNEST` Bulk Ingestion:** `2,202 ms` (`45,391 rows/sec`)
- **Full End-to-End Pipeline (`parse_selected_files`):** `2.63 seconds` (`PeakWorkingSetSize: 98.09 MB`)
