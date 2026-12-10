# ThadayamDesk

**Offline-First AI Cybercrime Investigation Workbench for Windows & Linux**

Developed by **[Jinsu J (@jinsu-2005)](https://github.com/jinsu-2005)** · [GitHub Releases](https://github.com/jinsu-2005/ThadayamDesk/releases) · [Report an Issue](https://github.com/jinsu-2005/ThadayamDesk/issues)

---

## Overview

**ThadayamDesk** is a native desktop investigative workstation built with **Tauri v2**, **Rust**, **React 19 + TypeScript**, and **local PostgreSQL 17**. It enables cybercrime investigators to ingest, verify, correlate, query, and report on telecom and financial evidence — **CDR**, **DoT IPDR**, **CAF KYC**, and **Bank Statements** — while keeping original evidence folders strictly **read-only** and cryptographically verified via **SHA-256**.

The application runs **100% offline by default** via local **Ollama** open-weights models (with built-in model directory management and an in-app model downloader), and also provides an **optional opt-in Google AI Studio (Gemini API)** engine for connected workstations.

---

## Key Capabilities

- **Native Desktop Experience (Windows 11 / Linux)**
  - Frameless integrated desktop titlebar with `File`, `Edit`, `View`, `Case`/`Admin`, and `Help` menus, native window controls, keyboard shortcuts (`Ctrl+N`, `Ctrl+B`, `Ctrl+I`, `Ctrl+F`, `Ctrl+L`, `Ctrl+1..6`), and a live `22px` status bar.
  - Full **English & Tamil (தமிழ்)** bilingual UI with bundled local fonts (`Noto Sans`, `Noto Sans Tamil`, `JetBrains Mono`) and Light / Dark / Auto themes — zero external CDNs.
- **Forensic Evidence Integrity & Intake**
  - Case-isolated workspaces with strict read-only evidence folder scanning and SHA-256 hashing on intake and on demand.
  - High-speed Rust parsers for multi-operator **CDR** (Jio / Airtel / Vi / BSNL CSV & XLSX), **DoT 2021 IPDR** (IPv4 / IPv6 / CGNAT), **CAF** (CSV / XLSX / PDF), and **Bank Statements** (SBI / HDFC / ICICI CSV / XLSX / PDF) with **zero silent row drops** (every rejected row is logged with its exact row number and reason).
  - Benchmarked at **100,000 CDR rows ingested end-to-end in 2.63 seconds** (98 MB peak RAM) on local PostgreSQL 17.
- **Deterministic Analysis & Cross-Case Correlation**
  - Filterable forensic tables, suspect number profiling, top contacts, late-night activity windows, call-forwarding and rapid credit-to-debit pattern indicators (framed strictly as investigative indicators for IO verification).
  - Cross-case shared indicator detection (Phone, IMEI, IP, Bank Account, Name) across an officer's cases while keeping chat memories strictly isolated per case.
  - Slide-over **Source Inspector** showing raw fields, exact row/page provenance, and 64-character SHA-256 hash on any table row, file, or chat citation click.
- **Flexible AI Engine — Local Ollama (Default) + Optional Google AI Studio**
  - **Local Ollama (Offline Default):** Auto-detects existing installations and custom `OLLAMA_MODELS` directories (or defaults to an app-local `ollama-models` folder on new machines), manages `ollama serve` on `127.0.0.1:11434`, lists installed models, and downloads new models in-app with live streaming progress.
  - **Google AI Studio (Opt-In Cloud):** Configure an API key (`x-goog-api-key`, stored locally outside git and never logged to audit trails) to use `gemini-3.8-flash` or any Gemini model available to your key; status bar clearly switches between `Offline · 127.0.0.1` and `Cloud API · Gemini`.
  - Live token streaming, English / தமிழ் / Tanglish support, grounded `[FileName, Row/Page]` clickable citations, anti-fabrication refusal when records are absent, and on-demand Legal Cell advisory disclaimers.
- **Versioned Document Drafting**
  - Reusable `{{placeholder}}` templates with strict missing-field validation.
  - Pure-Rust **DOCX**, **PDF**, and **TXT** generation into a separate output folder (never overwriting previous versions; mandatory extract disclaimer and source SHA-256 hashes included strictly on `REPORT` outputs and omitted on `LETTER` / `EMAIL_DRAFT`).
  - One-click **Open** and **Show in Folder** directly from document preview.
- **Role-Based Access Control & Tamper-Evident Audit Trail**
  - Strict backend RBAC separating **Investigating Officer (`IO`)** and **Administrator (`ADMIN`)** accounts, bcrypt password hashing, and automatic 30-minute inactivity lock preserving active session state.
  - PostgreSQL trigger-enforced **append-only SHA-256 hash-chained `audit_logs`** with CSV/JSON export and PII-redacted anonymised dataset export.
- **Built-In GitHub & Air-Gapped Software Updates**
  - `Help → Check for Updates...` checks **[jinsu-2005/ThadayamDesk Releases](https://github.com/jinsu-2005/ThadayamDesk/releases)** on demand, verifies downloaded installers against `SHA256SUMS.txt`, and supports **offline `.exe` + SHA-256 verification** for air-gapped workstations.

---

## Installation (Windows 11)

1. Download the latest **`ThadayamDesk_x.y.z_x64-setup.exe`** and **`SHA256SUMS.txt`** from **[GitHub Releases](https://github.com/jinsu-2005/ThadayamDesk/releases)**.
2. Verify the installer hash (optional but recommended):
   ```powershell
   Get-FileHash .\ThadayamDesk_0.1.0_x64-setup.exe -Algorithm SHA256
   ```
3. Run the installer and launch **ThadayamDesk**.
4. **Configure Local AI (Recommended):**
   - Install [Ollama for Windows](https://ollama.com) (or point ThadayamDesk to an existing `ollama.exe` and models directory).
   - Open **`Case → AI Engine Settings...`** (or click the active model in the bottom status bar) to link an existing models folder, download a recommended local model (`qwen3.5:4b`, `qwen3.5:9b`, `gemma4:e2b`), or enter an optional [Google AI Studio](https://aistudio.google.com) API key.

---

## Building From Source

### Prerequisites
- **Node.js 20+** & **pnpm 10+**
- **Rust 1.80+** (`cargo`, `rustc`)
- **PostgreSQL 17** running locally on `127.0.0.1:5432`
- **Ollama** (optional, for local LLM inference on `127.0.0.1:11434`)

### Commands
```bash
# Install frontend dependencies
pnpm install

# Run frontend checks & unit tests
pnpm format:check
pnpm lint
pnpm test

# Run Rust unit & integration tests (requires local PostgreSQL 17)
cargo test --manifest-path src-tauri/Cargo.toml -- --test-threads=1

# Run Playwright end-to-end visual & functional tests
pnpm test:e2e

# Build native desktop executable & Windows NSIS installer
pnpm tauri build --bundles nsis
```

---

## Architecture & Documentation

- [Architecture & Database Schema](docs/ARCHITECTURE_AND_DATABASE.md)
- [Security & Offline Isolation Report](docs/SECURITY_AND_OFFLINE_REPORT.md)
- [AI Model Documentation](docs/model-documentation.md)
- [100k-Row CDR Parser Benchmark Report](benchmarks/cdr-100k-benchmark-report.md)

---

## Author

**Jinsu J** — [github.com/jinsu-2005](https://github.com/jinsu-2005)  
Repository: [github.com/jinsu-2005/ThadayamDesk](https://github.com/jinsu-2005/ThadayamDesk)
