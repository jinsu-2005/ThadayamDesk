# ThadayamDesk — Security & Offline Operation Verification Report (Phase 4.2)

**Verification Date:** 2026-12-04  
**Scope:** Integrated `main` branch (`src/`, `dist/`, `src-tauri/`, local PostgreSQL 17.12, Playwright runtime traffic capture)

---

## 1. Offline & Network Isolation Verification

| Control | Verification Method | Result |
|---|---|---|
| **Zero external font/asset CDNs** | Static scan of `src/` & `dist/assets/*.css` + Playwright runtime `page.on('request')` across all 8 Theme×Language×Viewport matrix cells | **PASS** — `Noto Sans`, `Noto Sans Tamil`, and `JetBrains Mono` `.woff2`/`.woff` files bundled locally inside `dist/assets/`; `0` external URLs loaded at runtime. |
| **No external AI API calls** | `OllamaLlmProvider::new` enforces strict loopback-only URL validation (`127.0.0.1` / `localhost` / `[::1]`) and `reqwest` builds without TLS features (`default-features = false`); tested in `ollama::tests::rejects_non_loopback_hosts`. | **PASS** — External endpoints (`https://api.openai.com`, LAN IPs) rejected at construction time. |
| **No external database connections** | `CoreDb::validate_loopback_database_url` rejects any non-loopback host or `host`/`hostaddr` libpq parameter; local PostgreSQL 17.12 configured with `listen_addresses = '127.0.0.1'` and loopback-only `scram-sha-256` `pg_hba.conf`. | **PASS** — Verified live via `Get-NetTCPConnection -LocalPort 5432`: listens strictly on `127.0.0.1:5432` only. |
| **No inbound connections from other machines** | No HTTP/WebSocket server exposed by the Tauri desktop app; PostgreSQL bound exclusively to `127.0.0.1`. | **PASS** |
| **No telemetry, analytics, or auto-updaters** | Audited `package.json`, `Cargo.toml`, `tauri.conf.json`, and runtime Playwright network logs. | **PASS** — Zero telemetry SDKs, zero updater plugins, zero outbound requests. |
| **Restrictive Tauri CSP & Prototype Freeze** | Inspected `src-tauri/tauri.conf.json`. | **PASS** — `csp`: `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' asset: http://asset.localhost data: blob:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; media-src 'none'; object-src 'none'; frame-src 'none'; base-uri 'self'; form-action 'self'`; `freezePrototype: true`. |
| **Least-Privilege Tauri Capabilities** | Inspected `src-tauri/capabilities/main-capability.json`. | **PASS** — Scoped exclusively to `windows: ["main"]`; grants ONLY core window/event controls and `dialog:allow-open`. No `fs` write plugin, no `shell` execute plugin, no `http` plugin exposed to webview. |

---

## 2. Backend Authentication, RBAC & Data Protection

- **Password Storage (FR-1.4):** Passwords hashed off-executor using `bcrypt::DEFAULT_COST`; session tokens are 32-byte `OsRng` random hex stored strictly as SHA-256 digests (`sessions.token_hash`). Verified in `core_backend_tests`.
- **Configurable Inactivity Lock (FR-1.4):** Enforced in backend `AuthService::validate_session` (default 30 min, configurable `1..=480` min) and full-viewport opaque `LockScreenOverlay` preserving active case/tab state upon password re-entry. Verified deterministically via `MockClock` in Rust and Playwright Suite 1.
- **Backend RBAC Enforcement (FR-1.3):** Every one of the 38 IPC commands enforces role checks in Rust via `AuthService::require_role`. Direct backend invocations of `case_create`, `evidence_parse_selected`, `chat_send_message`, and `doc_generate` by an `ADMIN` session fail with `AUTH_FORBIDDEN_ROLE` and append an `AUTH_DENIED` entry to `audit_logs`. Verified in `core_backend_tests`, `llm_docs_tests`, `e2e_integrated_tests`, and Playwright Suite 1.
- **Forensic Read-Only Evidence Integrity (FR-4.1, FR-4.2, FR-12.6):** Evidence folders are opened read-only (`OpenOptions::new().read(true).write(false)`), hashed via streaming raw-byte SHA-256 before parsing, verified byte-for-byte unaltered after scanning/parsing, and strictly separated from system-managed versioned `output_folder_path` directories.
- **Zero Case Data in External Logs (NFR Security):** `tracing_subscriber` defaults to `warn` and logs only operational diagnostics — never evidence records, narrations, or subscriber PII.

---

## 3. Tamper-Evident Audit Log & Local Workstation Security Limitations

- **Application & Database Enforcement (FR-13.2):** `audit_logs` has a PostgreSQL `BEFORE UPDATE OR DELETE` trigger (`trg_audit_logs_no_update_delete`) blocking all mutations for every application role, paired with an advisory-locked cryptographic SHA-256 hash chain (`prev_entry_hash -> entry_hash`) unified across all four backend modules via `AuditService::record_event`.
- **Encryption at Rest & Local Privileged-User Threat Model (Honest Security Disclosure):**
  - On Windows 11 and Linux workstations, encryption at rest for PostgreSQL data directories and generated case outputs relies on full-disk / volume encryption (BitLocker on Windows 11, LUKS/dm-crypt on Ubuntu/Debian/Kali Linux) plus OS user-profile ACL isolation on the local PostgreSQL data directory (`pgdata`).
  - As with any purely offline single-workstation application, a malicious local OS Administrator / `root` user or PostgreSQL superuser who possesses full operating-system control over the investigator's machine could theoretically disable database triggers, drop tables, or rewrite the entire `audit_logs` hash chain offline.
  - **Recommended Operational Mitigation for Production Deployment:** Run the application under a non-privileged local workstation account, store PostgreSQL under a dedicated OS service account with restricted directory ACLs, enable BitLocker/LUKS full-disk encryption, and periodically export and archive signed/hashed audit chain tips (`admin_export_audit_logs`) to read-only supervisory media.
