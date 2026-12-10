# ThadayamDesk

**Offline-First AI Cybercrime Investigation Workbench for Windows & Linux**

Developed by **[Jinsu J (@jinsu-2005)](https://github.com/jinsu-2005)** · [Download Latest Release (v1.0)](https://github.com/jinsu-2005/ThadayamDesk/releases/latest) · [All Releases](https://github.com/jinsu-2005/ThadayamDesk/releases) · [Report an Issue](https://github.com/jinsu-2005/ThadayamDesk/issues)

---

## Overview

**ThadayamDesk** is a native desktop investigative workbench built with **Tauri v2**, **Rust**, **React 19 + TypeScript**, and **local PostgreSQL 17**. It helps cybercrime investigators ingest, cryptographically verify, correlate, query, and report on telecom and financial evidence — **CDR**, **DoT IPDR**, **CAF KYC**, and **Bank Statements** — while keeping original evidence folders strictly **read-only** and verified via **SHA-256**.

ThadayamDesk runs **100% offline by default** using local **Ollama** models (with built-in model directory management and an in-app model downloader), and also offers an **optional opt-in Google AI Studio (Gemini API)** engine for connected workstations.

---

## Interface Previews

| Investigator Workbench (Light) | Forensic CDR Explorer (Dark) |
| --- | --- |
| ![Investigator Workbench](design-previews/01-investigator-workbench-light.jpg) | ![CDR Explorer](design-previews/02-cdr-explorer-dark.jpg) |

| Evidence Intake & Documents | Admin Console & Audit Chain |
| --- | --- |
| ![Evidence Intake & Documents](design-previews/03-evidence-intake-and-docs-light.jpg) | ![Admin Console & Audit Chain](design-previews/04-admin-audit-dark.jpg) |

---

## Installation (Windows 11 x64)

1. Download **`ThadayamDesk_v1.0_x64-setup.exe`** (installer) or **`thadayam-desk.exe`** (portable) along with **`SHA256SUMS.txt`** from **[GitHub Releases](https://github.com/jinsu-2005/ThadayamDesk/releases/latest)**.
2. *(Recommended)* Verify the installer checksum before installing:
   ```powershell
   Get-FileHash .\ThadayamDesk_v1.0_x64-setup.exe -Algorithm SHA256
   ```
   Confirm the output matches `SHA256SUMS.txt`.
3. Run **`ThadayamDesk_v1.0_x64-setup.exe`** and launch **ThadayamDesk**.
4. Ensure **PostgreSQL 17** is running locally on `127.0.0.1:5432` (for source checkouts, run `.\scripts\start-app.ps1` which starts PostgreSQL 17 automatically before opening the desktop app).

---

## How to Use ThadayamDesk

### 1. Sign In & Workstation Security
- Launch **ThadayamDesk** and sign in with an **Investigating Officer (`IO`)** or **Administrator (`ADMIN`)** account.
  - **Investigating Officers (`IO`)** work inside case workspaces (evidence intake, forensic explorer, AI chat, cross-case links, and report drafting).
  - **Administrators (`ADMIN`)** manage officer accounts, inspect tamper-evident SHA-256 audit trails, export audit logs, and generate PII-redacted datasets.
- Workstations automatically lock after **30 minutes of inactivity** without losing your open case or active tab. You can also lock manually anytime via **`File → Lock Workstation`** (`Ctrl+L`).

### 2. Configure the AI Engine (Local Ollama or Google AI Studio)
Open **`Case → AI Engine Settings...`** (or click the active AI model pill in the bottom status bar):

- **Option A — Local Ollama (Default · 100% Offline):**
  1. If you already have Ollama installed and local models saved on disk (for example `D:\OLLAMA\models`), enter or browse to that **Models Directory** — ThadayamDesk links your existing models immediately without re-downloading.
  2. On a fresh machine without local models, install [Ollama for Windows](https://ollama.com), leave the default app-local models directory (or choose a custom drive), click **Start Local Server**, and download a recommended model directly inside ThadayamDesk (`qwen3.5:4b` for 4–6 GB VRAM laptops, `qwen3.5:9b` or `gemma4:e2b` for higher-memory workstations) with live streaming progress.
  3. Select your installed model, click **Test Connection**, and click **Save & Activate**.
  4. The bottom status bar displays **`Offline · 127.0.0.1`** and the active local model name.
- **Option B — Google AI Studio (Optional Opt-In Cloud):**
  1. Switch mode to **Google AI Studio (Gemini API)**.
  2. Paste your API key from [aistudio.google.com](https://aistudio.google.com) (stored locally outside git and never written to audit logs).
  3. Pick a Gemini model (default `gemini-3.8-flash`), click **Test Connection**, and click **Save & Activate**.
  4. The status bar switches clearly to **`Cloud API · Gemini`** so you always know when external API inference is active.

### 3. Create a Case & Ingest Read-Only Evidence
1. Press **`Ctrl+N`** (or **`File → New Case...`**) and enter the Case Number / Crime Number, Title, Station / Unit, and Description.
2. Open the **Evidence** tab (`Ctrl+1`) and select the local folder containing your case files.
   - **Original evidence files are never modified, renamed, or moved.** Every file is opened read-only and hashed with **SHA-256** immediately.
3. Click **Scan & Ingest Evidence** to parse supported files into the case-isolated database:
   - **CDR:** Multi-operator CSV / XLSX (Jio, Airtel, Vi, BSNL)
   - **IPDR:** DoT 2021 compliant CSV / XLSX (IPv4, IPv6, CGNAT)
   - **CAF KYC:** CSV / XLSX / PDF
   - **Bank Statements:** SBI / HDFC / ICICI CSV / XLSX / PDF
4. Review the **Parse Audit** summary — zero rows are silently dropped; any malformed row is logged with its exact file name, row number, and reason.
5. Click **Verify Integrity** at any time (`Case → Verify Evidence Integrity`) to re-hash all files and confirm no evidence has been altered.

### 4. Inspect Records & Run Deterministic Analysis
- Switch to **Forensic Explorer** (`Ctrl+2`) to filter CDR, IPDR, CAF, and Bank rows by phone number, IMEI, IP address, account number, date range, or free-text search.
- Switch to **Analysis** (`Ctrl+3`) to inspect automated suspect profiles, top frequent contacts, late-night activity patterns, call-forwarding flags, and rapid credit-to-debit movement indicators.
- Click **any row, file, or citation** to open the slide-over **Source Inspector** (`Ctrl+I`), displaying raw parsed columns, exact source file & row/page provenance, and the full 64-character SHA-256 hash.

### 5. Ask Questions in Investigation Chat (English · தமிழ் · Tanglish)
1. Open the **Chat** tab (`Ctrl+4`). Chat context is strictly isolated to the currently selected case.
2. Ask investigative questions in **English**, **Tamil (தமிழ்)**, or **Tanglish**, such as:
   - *"Who did 9840123456 call most frequently between midnight and 5 AM?"*
   - *"Trace rapid credit-to-debit transfers above ₹50,000 in the HDFC statement."*
   - *"9840123456 யாருடன் அதிகம் பேசியது?"*
3. Responses stream token-by-token and include clickable **`[FileName, Row/Page]`** citations. Clicking any citation immediately opens the exact backing record in the **Source Inspector**.
4. If a phone number, account, or record is not present in the ingested case files, the assistant explicitly refuses to fabricate data.

### 6. Discover Cross-Case Links
- Open **Cross-Case** (`Ctrl+5`) to automatically surface shared **Phone Numbers, IMEIs, IP Addresses, Bank Accounts, and Names** appearing across your other assigned cases — without leaking chat history between cases.

### 7. Draft & Export Official Documents (DOCX / PDF / TXT)
1. Open the **Documents** tab (`Ctrl+6`).
2. Choose a reusable `{{placeholder}}` template (**Report**, **Letter**, or **Email Draft**), fill in the required fields (validated before generation), and choose **DOCX**, **PDF**, or **TXT**.
3. Generated outputs are written as **immutable versioned files** into a separate output directory (never overwriting previous versions and never touching the evidence folder):
   - **`REPORT`** outputs automatically include source file SHA-256 hashes and extract verification disclaimers.
   - **`LETTER`** and **`EMAIL_DRAFT`** outputs keep clean correspondence formatting.
4. Click **Open** to launch the generated file in Word/PDF viewer, or **Folder** to reveal it in Windows File Explorer.

### 8. Manage Users & Audit Trails (Admin Console)
- Sign in as an **Administrator** to create or deactivate officer accounts, review the PostgreSQL trigger-enforced **append-only SHA-256 hash-chained `audit_logs`**, verify chain integrity, export audit logs (`CSV` / `JSON`), or export PII-redacted datasets.

### 9. Check for Software Updates (Online GitHub or Air-Gapped Offline)
- Open **`Help → Check for Updates...`**:
  - **Connected Workstations:** Checks **[GitHub Releases](https://github.com/jinsu-2005/ThadayamDesk/releases)** strictly on click (never phones home in the background), downloads the newer installer with live progress, verifies its SHA-256 hash against `SHA256SUMS.txt`, and launches the setup wizard.
  - **Air-Gapped Workstations:** Browse to an offline `.exe` installer copied via media, paste its expected SHA-256 from `SHA256SUMS.txt`, and let ThadayamDesk verify integrity before launching.

---

## Menu Bar & Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` | Create a new case (`File → New Case...`) |
| `Ctrl+B` | Toggle case sidebar (`View → Toggle Sidebar`) |
| `Ctrl+I` | Toggle right Source Inspector drawer (`View → Source Inspector`) |
| `Ctrl+F` | Focus filter / search input |
| `Ctrl+L` | Lock workstation immediately (`File → Lock Workstation`) |
| `Ctrl+1` … `Ctrl+6` | Jump directly to Evidence, Explorer, Analysis, Chat, Cross-Case, Documents |
| `F1` | Open Keyboard Shortcuts reference |
| `View → Theme` | Switch between Light, Dark, and System Auto themes |
| `View → Language` | Toggle instantly between **English** and **தமிழ் (Tamil)** |

---

## Core Engineering Highlights

- **Zero External Runtime Dependencies:** Bundled local fonts (`Noto Sans`, `Noto Sans Tamil`, `JetBrains Mono`), local PostgreSQL 17 on `127.0.0.1:5432`, and loopback Ollama on `127.0.0.1:11434`.
- **High-Throughput Rust Parsers:** Benchmarked at **100,000 CDR rows ingested end-to-end in 2.63 seconds** (98 MB peak RAM) on local PostgreSQL 17.
- **Forensic & Security Controls:** Strict backend RBAC (`IO` vs `ADMIN`), bcrypt password hashing, read-only evidence scanning, trigger-enforced append-only SHA-256 audit hash chain, and allowlisted OS file/URL openers.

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

## Architecture & Technical Documentation

- [Architecture & Database Schema](docs/ARCHITECTURE_AND_DATABASE.md)
- [Security & Offline Isolation Report](docs/SECURITY_AND_OFFLINE_REPORT.md)
- [AI Model Documentation](docs/model-documentation.md)
- [100k-Row CDR Parser Benchmark Report](benchmarks/cdr-100k-benchmark-report.md)

---

## Author

**Jinsu J** — [github.com/jinsu-2005](https://github.com/jinsu-2005)  
Repository: [github.com/jinsu-2005/ThadayamDesk](https://github.com/jinsu-2005/ThadayamDesk)
