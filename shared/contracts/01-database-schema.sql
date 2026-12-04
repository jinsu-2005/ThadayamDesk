-- ============================================================================
-- ThadayamDesk — Locked PostgreSQL Schema Contract (v1.0.0)
-- Authoritative reference owned exclusively by the Orchestrator.
-- Mirrors src-tauri/migrations/0001_initial_schema.sql.
-- PostgreSQL 17 (localhost 127.0.0.1 only, UTF-8).
-- ============================================================================

CREATE EXTENSION IF NOT EXISTS "pgcrypto";

-- 1. Users & Authentication (FR-1.1 .. FR-1.4)
CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username TEXT NOT NULL UNIQUE,
    full_name TEXT NOT NULL,
    badge_number TEXT,
    role TEXT NOT NULL CHECK (role IN ('IO', 'ADMIN')),
    password_hash TEXT NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    inactivity_timeout_mins INTEGER NOT NULL DEFAULT 30 CHECK (inactivity_timeout_mins >= 1 AND inactivity_timeout_mins <= 480),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_login_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK (role IN ('IO', 'ADMIN')),
    is_locked BOOLEAN NOT NULL DEFAULT FALSE,
    last_activity_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_sessions_user_id ON sessions(user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires_at ON sessions(expires_at);

-- 2. Case Management (FR-2.1 .. FR-2.4, FR-12.6)
CREATE TABLE IF NOT EXISTS cases (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    crime_number TEXT NOT NULL,
    incident_date DATE NOT NULL,
    police_station TEXT NOT NULL,
    district TEXT NOT NULL,
    description TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'OPEN' CHECK (status IN ('OPEN', 'IN_PROGRESS', 'UNDER_REVIEW', 'CLOSED')),
    evidence_folder_path TEXT,
    output_folder_path TEXT NOT NULL,
    last_activity_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (owner_user_id, crime_number)
);

CREATE INDEX IF NOT EXISTS idx_cases_owner_activity ON cases(owner_user_id, last_activity_at DESC);

-- 3. Evidence Inventory & Integrity (FR-3.1 .. FR-3.5, FR-4.1, FR-4.2)
CREATE TABLE IF NOT EXISTS evidence_files (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    file_name TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    absolute_path TEXT NOT NULL,
    file_size_bytes BIGINT NOT NULL CHECK (file_size_bytes >= 0),
    sha256_hash TEXT NOT NULL CHECK (length(sha256_hash) = 64),
    file_format TEXT NOT NULL CHECK (file_format IN (
        'CSV', 'XLSX', 'XLS', 'PDF_NATIVE', 'PDF_SCANNED', 'IMAGE', 'TEXT', 'UNSUPPORTED'
    )),
    detected_record_type TEXT NOT NULL CHECK (detected_record_type IN (
        'CDR', 'IPDR', 'CAF', 'BANK_STATEMENT', 'OTHER'
    )),
    confirmed_record_type TEXT NOT NULL CHECK (confirmed_record_type IN (
        'CDR', 'IPDR', 'CAF', 'BANK_STATEMENT', 'OTHER'
    )),
    status TEXT NOT NULL CHECK (status IN (
        'READY', 'PARSING', 'PARSED', 'NEEDS_OCR', 'OCR_DONE', 'UNSUPPORTED', 'ERROR'
    )),
    skip_reason TEXT,
    rows_read INTEGER NOT NULL DEFAULT 0,
    rows_imported INTEGER NOT NULL DEFAULT 0,
    rows_rejected INTEGER NOT NULL DEFAULT 0,
    warnings_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    first_read_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_parsed_at TIMESTAMPTZ,
    UNIQUE (case_id, relative_path)
);

CREATE INDEX IF NOT EXISTS idx_evidence_files_case_id ON evidence_files(case_id);
CREATE INDEX IF NOT EXISTS idx_evidence_files_sha256 ON evidence_files(sha256_hash);

-- 4. Resumable Parse Jobs & Rejected Rows (FR-3.3, FR-5.6, NFR Reliability)
CREATE TABLE IF NOT EXISTS parse_jobs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    initiated_by UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    status TEXT NOT NULL CHECK (status IN ('QUEUED', 'RUNNING', 'PAUSED', 'COMPLETED', 'PARTIAL', 'FAILED')),
    selected_file_ids UUID[] NOT NULL,
    processed_file_ids UUID[] NOT NULL DEFAULT '{}',
    checkpoint_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_parse_jobs_case_status ON parse_jobs(case_id, status);

CREATE TABLE IF NOT EXISTS parse_rejections (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    row_number INTEGER NOT NULL CHECK (row_number >= 1),
    raw_excerpt TEXT NOT NULL,
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_parse_rejections_file ON parse_rejections(evidence_file_id, row_number);

-- 5. Parsed Telecom & Financial Records with Row-Level Provenance (FR-5.1 .. FR-5.5)
CREATE TABLE IF NOT EXISTS cdr_records (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    source_row_number INTEGER NOT NULL CHECK (source_row_number >= 1),
    calling_number TEXT NOT NULL,
    called_number TEXT NOT NULL,
    call_timestamp TIMESTAMPTZ NOT NULL,
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds >= 0),
    call_type TEXT NOT NULL CHECK (call_type IN ('IN', 'OUT', 'SMS_IN', 'SMS_OUT', 'CF', 'OTHER')),
    imei TEXT,
    imsi TEXT,
    cell_id TEXT,
    tower_location TEXT,
    operator TEXT,
    raw_calling_number TEXT NOT NULL,
    raw_called_number TEXT NOT NULL,
    is_duplicate BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX IF NOT EXISTS idx_cdr_case_time ON cdr_records(case_id, call_timestamp);
CREATE INDEX IF NOT EXISTS idx_cdr_case_calling ON cdr_records(case_id, calling_number);
CREATE INDEX IF NOT EXISTS idx_cdr_case_called ON cdr_records(case_id, called_number);
CREATE INDEX IF NOT EXISTS idx_cdr_case_imei ON cdr_records(case_id, imei) WHERE imei IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_cdr_file_row ON cdr_records(evidence_file_id, source_row_number);

CREATE TABLE IF NOT EXISTS ipdr_records (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    source_row_number INTEGER NOT NULL CHECK (source_row_number >= 1),
    subscriber_number TEXT,
    source_ip TEXT NOT NULL,
    source_port INTEGER,
    destination_ip TEXT NOT NULL,
    destination_port INTEGER,
    public_ip TEXT,
    public_port INTEGER,
    nat_type TEXT CHECK (nat_type IN ('IPV4_NO_NAT', 'IPV4_CGNAT', 'IPV6_NO_NAT', 'IPV6_NAT')),
    session_start TIMESTAMPTZ NOT NULL,
    session_end TIMESTAMPTZ,
    data_volume_bytes BIGINT CHECK (data_volume_bytes IS NULL OR data_volume_bytes >= 0),
    imei TEXT,
    cell_id TEXT,
    is_duplicate BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX IF NOT EXISTS idx_ipdr_case_time ON ipdr_records(case_id, session_start);
CREATE INDEX IF NOT EXISTS idx_ipdr_case_sub ON ipdr_records(case_id, subscriber_number) WHERE subscriber_number IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_ipdr_case_src_ip ON ipdr_records(case_id, source_ip);
CREATE INDEX IF NOT EXISTS idx_ipdr_case_pub_ip ON ipdr_records(case_id, public_ip) WHERE public_ip IS NOT NULL;

CREATE TABLE IF NOT EXISTS caf_records (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    source_row_or_page TEXT NOT NULL,
    phone_number TEXT NOT NULL,
    subscriber_name TEXT,
    father_or_spouse_name TEXT,
    date_of_birth TEXT,
    address TEXT,
    id_type TEXT,
    id_number TEXT,
    sim_iccid TEXT,
    imei_at_activation TEXT,
    activation_date TEXT,
    operator TEXT,
    circle TEXT
);

CREATE INDEX IF NOT EXISTS idx_caf_case_phone ON caf_records(case_id, phone_number);
CREATE INDEX IF NOT EXISTS idx_caf_case_imei ON caf_records(case_id, imei_at_activation) WHERE imei_at_activation IS NOT NULL;

CREATE TABLE IF NOT EXISTS bank_transactions (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    source_row_or_page TEXT NOT NULL,
    account_number TEXT,
    bank_name TEXT,
    txn_date TIMESTAMPTZ NOT NULL,
    narration TEXT NOT NULL,
    debit_amount NUMERIC(18, 2),
    credit_amount NUMERIC(18, 2),
    balance_amount NUMERIC(18, 2),
    mode TEXT CHECK (mode IN ('UPI', 'IMPS', 'NEFT', 'RTGS', 'ATM', 'POS', 'CHEQUE', 'CASH', 'OTHER')),
    counterparty TEXT,
    reference_number TEXT,
    is_duplicate BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX IF NOT EXISTS idx_bank_case_date ON bank_transactions(case_id, txn_date);
CREATE INDEX IF NOT EXISTS idx_bank_case_acct ON bank_transactions(case_id, account_number) WHERE account_number IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_bank_case_ref ON bank_transactions(case_id, reference_number) WHERE reference_number IS NOT NULL;

-- 6. Optional OCR Extracts (FR-6.1 .. FR-6.5)
CREATE TABLE IF NOT EXISTS ocr_extracts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    page_number INTEGER NOT NULL CHECK (page_number >= 1),
    extracted_text TEXT NOT NULL,
    confidence_score REAL NOT NULL CHECK (confidence_score >= 0.0 AND confidence_score <= 1.0),
    label TEXT NOT NULL DEFAULT 'processed extract (OCR)',
    needs_review BOOLEAN NOT NULL DEFAULT FALSE,
    reviewed_by UUID REFERENCES users(id),
    reviewed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (evidence_file_id, page_number)
);

-- 7. Cross-Case Shared Indicator Index (FR-2.4)
CREATE TABLE IF NOT EXISTS case_indicators (
    id BIGSERIAL PRIMARY KEY,
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    owner_user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    indicator_type TEXT NOT NULL CHECK (indicator_type IN ('PHONE', 'IMEI', 'BANK_ACCOUNT', 'NAME', 'IP')),
    normalized_value TEXT NOT NULL,
    evidence_file_id UUID NOT NULL REFERENCES evidence_files(id) ON DELETE CASCADE,
    source_location TEXT NOT NULL,
    record_table TEXT NOT NULL CHECK (record_table IN ('cdr_records', 'ipdr_records', 'caf_records', 'bank_transactions')),
    record_id BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_indicators_owner_lookup
    ON case_indicators(owner_user_id, indicator_type, normalized_value);
CREATE INDEX IF NOT EXISTS idx_indicators_case_id
    ON case_indicators(case_id);

-- 8. Case-Isolated Chat History & Summaries (FR-7.1 .. FR-7.5, FR-11.1 .. FR-11.3)
CREATE TABLE IF NOT EXISTS chat_messages (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    role TEXT NOT NULL CHECK (role IN ('USER', 'ASSISTANT', 'SYSTEM')),
    language TEXT NOT NULL DEFAULT 'en' CHECK (language IN ('en', 'ta', 'ta-en')),
    content TEXT NOT NULL,
    citations_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    tool_calls_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    is_legal_advisory BOOLEAN NOT NULL DEFAULT FALSE,
    is_ocr_sourced BOOLEAN NOT NULL DEFAULT FALSE,
    ocr_confidence REAL,
    model_name TEXT,
    model_version TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_chat_case_created ON chat_messages(case_id, created_at ASC);

CREATE TABLE IF NOT EXISTS chat_summaries (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    covered_up_to_message_id UUID NOT NULL REFERENCES chat_messages(id) ON DELETE CASCADE,
    summary_text TEXT NOT NULL,
    token_estimate INTEGER NOT NULL CHECK (token_estimate >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_chat_summaries_case ON chat_summaries(case_id, created_at DESC);

-- 9. Document Templates & Versioned Outputs (FR-4.3, FR-4.4, FR-12.1 .. FR-12.6)
CREATE TABLE IF NOT EXISTS document_templates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN ('REPORT', 'LETTER', 'EMAIL_DRAFT')),
    target_org TEXT,
    language TEXT NOT NULL DEFAULT 'en' CHECK (language IN ('en', 'ta', 'ta-en')),
    template_body TEXT NOT NULL,
    placeholders_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    uploaded_by UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS generated_documents (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    case_id UUID NOT NULL REFERENCES cases(id) ON DELETE CASCADE,
    template_id UUID REFERENCES document_templates(id) ON DELETE SET NULL,
    doc_type TEXT NOT NULL CHECK (doc_type IN ('REPORT', 'LETTER', 'EMAIL_DRAFT')),
    format TEXT NOT NULL CHECK (format IN ('DOCX', 'PDF', 'TXT')),
    title TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1),
    file_path TEXT NOT NULL,
    sha256_hash TEXT NOT NULL CHECK (length(sha256_hash) = 64),
    source_file_hashes_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    disclaimer_included BOOLEAN NOT NULL,
    generated_by UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    model_name TEXT NOT NULL,
    model_version TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (case_id, title, format, version)
);

CREATE INDEX IF NOT EXISTS idx_generated_docs_case ON generated_documents(case_id, created_at DESC);

-- 10. Local AI Model Releases (FR-15.2, FR-15.9)
CREATE TABLE IF NOT EXISTS model_releases (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    model_name TEXT NOT NULL,
    version TEXT NOT NULL,
    provider TEXT NOT NULL CHECK (provider IN ('MOCK', 'OLLAMA')),
    license TEXT NOT NULL,
    sha256_hash TEXT NOT NULL CHECK (length(sha256_hash) = 64),
    is_active BOOLEAN NOT NULL DEFAULT FALSE,
    config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    installed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    installed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (model_name, version)
);

-- 11. Append-Only Tamper-Evident Audit Trail (FR-13.1 .. FR-13.3, FR-15.9)
CREATE TABLE IF NOT EXISTS audit_logs (
    id BIGSERIAL PRIMARY KEY,
    event_id UUID NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    event_type TEXT NOT NULL CHECK (event_type IN (
        'LOGIN', 'LOGIN_FAILED', 'LOGOUT', 'LOCK', 'UNLOCK',
        'CASE_CREATE', 'CASE_ACCESS', 'FOLDER_ASSIGN', 'FILE_SCAN',
        'FILE_PARSE', 'OCR_RUN', 'ANALYSIS_QUERY', 'CHAT_QUERY',
        'DOC_GENERATE', 'AUDIT_EXPORT', 'ANONYMISED_EXPORT',
        'USER_MANAGE', 'MODEL_UPDATE', 'AUTH_DENIED'
    )),
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    username TEXT NOT NULL,
    user_role TEXT CHECK (user_role IS NULL OR user_role IN ('IO', 'ADMIN')),
    computer_name TEXT NOT NULL,
    case_id UUID REFERENCES cases(id) ON DELETE SET NULL,
    source_file_ref TEXT,
    model_version TEXT,
    details_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    prev_entry_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL CHECK (length(entry_hash) = 64),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_audit_logs_created ON audit_logs(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_event_type ON audit_logs(event_type);
CREATE INDEX IF NOT EXISTS idx_audit_logs_user_id ON audit_logs(user_id);
CREATE INDEX IF NOT EXISTS idx_audit_logs_case_id ON audit_logs(case_id);

-- Enforce FR-13.2 at the database layer: no role may UPDATE or DELETE audit_logs
CREATE OR REPLACE FUNCTION enforce_audit_logs_append_only()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION 'FR-13.2 violation: audit_logs is strictly append-only; % is prohibited', TG_OP;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_audit_logs_no_update_delete ON audit_logs;
CREATE TRIGGER trg_audit_logs_no_update_delete
    BEFORE UPDATE OR DELETE ON audit_logs
    FOR EACH ROW
    EXECUTE FUNCTION enforce_audit_logs_append_only();
