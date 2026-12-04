//! Core Backend integration tests against isolated PostgreSQL database `app_wt_core`.
//! Covers: auth & bcrypt, RBAC denial + AUTH_DENIED logging, deterministic MockClock
//! 30-min inactivity lock, read-only SHA-256 evidence scanning & tamper detection,
//! FR-13.2 append-only audit trigger & hash-chain verification, IO case isolation,
//! migration idempotency & logical DB backup/recovery, and FR-15.6 anonymised export.

use std::fs;
use std::path::Path;

use chrono::{Duration, NaiveDate, Utc};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use rust_xlsxwriter::Workbook;
use sqlx::Row;
use tempfile::tempdir;
use uuid::Uuid;

use thadayam_desk_lib::audit::{event_types, AuditEventInput, AuditService};
use thadayam_desk_lib::auth::{AuthService, Clock, CreateUserInput, MockClock, SystemClock};
use thadayam_desk_lib::contracts::{
    AuditQueryFilter, CaseStatus, CreateCaseInput, EvidenceFileFormat, EvidenceFileStatus,
    EvidenceRecordType, UserRole,
};
use thadayam_desk_lib::db::{
    list_model_releases, register_model_release, CoreDb, RegisterModelReleaseInput,
    DEFAULT_ADMIN_PASSWORD, DEFAULT_ADMIN_USERNAME, DEFAULT_IO_PASSWORD, DEFAULT_IO_USERNAME,
    DEFAULT_MOCK_MODEL_NAME, DEFAULT_MOCK_MODEL_VERSION,
};
use thadayam_desk_lib::error::{AppError, ErrorCode};
use thadayam_desk_lib::evidence::{CaseService, EvidenceScanner};
use thadayam_desk_lib::integrity::compute_file_sha256_readonly;

fn test_database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/app_wt_core".to_string()
    })
}

fn short_id() -> String {
    Uuid::new_v4().to_string()[..8].to_string()
}

fn write_native_text_pdf(path: &Path, text: &str) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![50.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal(text)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

fn write_scanned_pdf(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = Content {
        operations: vec![Operation::new("q", vec![]), Operation::new("Q", vec![])],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

#[tokio::test]
async fn test_loopback_enforcement_and_auth_login_bcrypt_lifecycle() {
    // Non-loopback DB URLs must be rejected before connecting.
    let remote_err =
        CoreDb::connect_and_migrate("postgres://postgres:pw@192.168.10.25:5432/app_wt_core")
            .await
            .unwrap_err();
    assert_eq!(remote_err.code, ErrorCode::ValidationError);

    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .expect("connect_and_migrate must succeed on loopback app_wt_core");
    let pool = db.pool();
    let clock = SystemClock;

    // Verify seeded bcrypt hashes (never plaintext) for admin & io_chennai.
    let stored_hashes: Vec<(String, String)> =
        sqlx::query("SELECT username, password_hash FROM users WHERE username IN ($1, $2)")
            .bind(DEFAULT_ADMIN_USERNAME)
            .bind(DEFAULT_IO_USERNAME)
            .fetch_all(pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.get("username"), r.get("password_hash")))
            .collect();

    assert_eq!(stored_hashes.len(), 2);
    for (uname, hash) in &stored_hashes {
        assert!(
            hash.starts_with("$2b$") || hash.starts_with("$2y$") || hash.starts_with("$2a$"),
            "password_hash for {uname} must be bcrypt"
        );
        assert_ne!(hash, DEFAULT_ADMIN_PASSWORD);
        assert_ne!(hash, DEFAULT_IO_PASSWORD);
    }

    // Verify default mock-deterministic model release is seeded and active.
    let models = list_model_releases(pool).await.unwrap();
    assert!(models.iter().any(|m| {
        m.model_name == DEFAULT_MOCK_MODEL_NAME
            && m.version == DEFAULT_MOCK_MODEL_VERSION
            && m.is_active
    }));

    // Invalid credentials -> AuthInvalidCredentials + LOGIN_FAILED audit event.
    let bad_pw = AuthService::login(pool, DEFAULT_IO_USERNAME, "WrongPassword!99", &clock)
        .await
        .unwrap_err();
    assert_eq!(bad_pw.code, ErrorCode::AuthInvalidCredentials);

    let bad_user = AuthService::login(pool, "nonexistent_officer_xyz", "Officer@123456", &clock)
        .await
        .unwrap_err();
    assert_eq!(bad_user.code, ErrorCode::AuthInvalidCredentials);

    // Valid logins for IO and ADMIN.
    let io_session = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .expect("IO login should succeed");
    assert_eq!(io_session.user.role, UserRole::Io);
    assert_eq!(io_session.session_token.len(), 64);
    assert!(!io_session.is_locked);
    assert!(io_session.user.last_login_at.is_some());

    // Raw session token must NEVER be stored in sessions table (only SHA-256 hash).
    let raw_token_matches: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE token_hash = $1")
            .bind(&io_session.session_token)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(raw_token_matches, 0);

    let admin_session =
        AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
            .await
            .expect("Admin login should succeed");
    assert_eq!(admin_session.user.role, UserRole::Admin);

    // Admin user management: list, create, deactivate & revoke sessions.
    let users = AuthService::list_users(pool, &admin_session.session_token, &clock)
        .await
        .unwrap();
    assert!(users.len() >= 2);

    let new_username = format!("io_temp_{}", short_id());
    let created = AuthService::create_user(
        pool,
        &admin_session.session_token,
        CreateUserInput {
            username: new_username.clone(),
            full_name: "Temp Test Officer".to_string(),
            badge_number: Some("TNCCW-TMP-99".to_string()),
            role: UserRole::Io,
            password: "TempOfficer@2026".to_string(),
            inactivity_timeout_mins: Some(30),
        },
        &clock,
    )
    .await
    .unwrap();
    assert_eq!(created.username, new_username);
    assert_eq!(created.role, UserRole::Io);

    let temp_session = AuthService::login(pool, &new_username, "TempOfficer@2026", &clock)
        .await
        .unwrap();

    // Disable temp user -> immediately revokes session and blocks future login.
    let disabled = AuthService::update_user_status(
        pool,
        &admin_session.session_token,
        created.id,
        false,
        None,
        &clock,
    )
    .await
    .unwrap();
    assert!(!disabled.is_active);

    let revoked_err = AuthService::validate_session(pool, &temp_session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(revoked_err.code, ErrorCode::AuthUnauthenticated);

    let disabled_login_err = AuthService::login(pool, &new_username, "TempOfficer@2026", &clock)
        .await
        .unwrap_err();
    assert_eq!(disabled_login_err.code, ErrorCode::AuthInvalidCredentials);

    // Logout removes session cleanly.
    AuthService::logout(pool, &io_session.session_token)
        .await
        .unwrap();
    let after_logout = AuthService::validate_session(pool, &io_session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(after_logout.code, ErrorCode::AuthUnauthenticated);

    AuthService::logout(pool, &admin_session.session_token)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_backend_rbac_denials_and_auth_denied_audit_logs() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let admin = AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
        .await
        .unwrap();
    let io = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();

    // ADMIN MUST be rejected on all IO investigative actions (FR-1.3).
    let forbidden_for_admin = [
        "chat:send",
        "evidence:parse",
        "document:generate",
        "case:create",
    ];
    for action in forbidden_for_admin {
        let err =
            AuthService::require_role(pool, &admin.session_token, UserRole::Io, action, &clock)
                .await
                .unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::AuthForbiddenRole,
            "ADMIN must receive AuthForbiddenRole on {action}"
        );
    }

    // Defense-in-depth: direct CaseService call with ADMIN user_id also fails with AuthForbiddenRole.
    let tmp = tempdir().unwrap();
    let direct_case_err = CaseService::create_case(
        pool,
        admin.user.id,
        CreateCaseInput {
            crime_number: format!("CR/ADMIN/{}", short_id()),
            incident_date: NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(),
            police_station: "Chennai Cyber".to_string(),
            district: "Chennai".to_string(),
            description: "Admin should never be allowed to create a case".to_string(),
        },
        tmp.path(),
    )
    .await
    .unwrap_err();
    assert_eq!(direct_case_err.code, ErrorCode::AuthForbiddenRole);

    // IO MUST be rejected on all ADMIN actions.
    let io_audit_err = AuthService::require_role(
        pool,
        &io.session_token,
        UserRole::Admin,
        "admin:audit_view",
        &clock,
    )
    .await
    .unwrap_err();
    assert_eq!(io_audit_err.code, ErrorCode::AuthForbiddenRole);

    let io_users_err = AuthService::list_users(pool, &io.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(io_users_err.code, ErrorCode::AuthForbiddenRole);

    let io_audit_actor_err =
        AuditService::query_audit_logs_for_actor(pool, &AuditQueryFilter::default(), &io.user)
            .await
            .unwrap_err();
    assert_eq!(io_audit_actor_err.code, ErrorCode::AuthForbiddenRole);

    // Confirm AUTH_DENIED events were recorded in audit_logs for both ADMIN and IO denials.
    let denied_logs = AuditService::query_audit_logs_for_actor(
        pool,
        &AuditQueryFilter {
            event_type: Some(event_types::AUTH_DENIED.to_string()),
            limit: Some(50),
            ..Default::default()
        },
        &admin.user,
    )
    .await
    .unwrap();
    assert!(denied_logs.chain_verified);

    let actions_logged: Vec<String> = denied_logs
        .rows
        .iter()
        .filter_map(|r| r.details.get("action").and_then(|v| v.as_str()))
        .map(ToOwned::to_owned)
        .collect();

    for expected_action in [
        "chat:send",
        "evidence:parse",
        "document:generate",
        "case:create",
        "admin:audit_view",
        "admin:users_manage",
    ] {
        assert!(
            actions_logged.iter().any(|a| a == expected_action),
            "Expected AUTH_DENIED audit entry for action '{expected_action}'"
        );
    }

    AuthService::logout(pool, &admin.session_token)
        .await
        .unwrap();
    AuthService::logout(pool, &io.session_token).await.unwrap();
}

#[tokio::test]
async fn test_deterministic_inactivity_lock_and_unlock_with_mock_clock() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();

    let clock = MockClock::new(Utc::now());
    let session = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();
    assert_eq!(session.inactivity_timeout_mins, 30);

    // 29 minutes idle -> still active and valid.
    clock.advance_mins(29);
    let still_valid = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .expect("Session should remain active at 29 minutes");
    assert!(!still_valid.is_locked);

    // 1 more minute (total 30 minutes idle) -> auto-locked!
    clock.advance_mins(1);
    let locked_err = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(locked_err.code, ErrorCode::AuthSessionLocked);

    // Touching activity while already timed out must NOT revive the locked session.
    let touch = AuthService::touch_activity(pool, &session.session_token, &clock)
        .await
        .unwrap();
    assert!(touch.is_locked);

    // Wrong password cannot unlock.
    let wrong_unlock =
        AuthService::unlock_session(pool, &session.session_token, "WrongUnlock@123", &clock)
            .await
            .unwrap_err();
    assert_eq!(wrong_unlock.code, ErrorCode::AuthInvalidCredentials);

    // Still locked after wrong password attempt.
    let still_locked = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(still_locked.code, ErrorCode::AuthSessionLocked);

    // Correct password unlocks and preserves the exact same session token.
    let unlocked =
        AuthService::unlock_session(pool, &session.session_token, DEFAULT_IO_PASSWORD, &clock)
            .await
            .expect("Correct password must unlock session");
    assert_eq!(unlocked.session_token, session.session_token);
    assert!(!unlocked.is_locked);
    assert_eq!(unlocked.last_activity_at, clock.now());

    // Valid again for another 29 minutes after unlock.
    clock.advance_mins(29);
    let valid_again = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .unwrap();
    assert!(!valid_again.is_locked);

    // Advancing past session TTL (12h) expires the session.
    // First also verify manual lock_session + unlock_session works cleanly.
    AuthService::lock_session(pool, &session.session_token)
        .await
        .unwrap();
    let manual_locked = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(manual_locked.code, ErrorCode::AuthSessionLocked);

    let manual_unlocked =
        AuthService::unlock_session(pool, &session.session_token, DEFAULT_IO_PASSWORD, &clock)
            .await
            .unwrap();
    assert!(!manual_unlocked.is_locked);

    clock.advance(Duration::hours(13));
    let expired_err = AuthService::validate_session(pool, &session.session_token, &clock)
        .await
        .unwrap_err();
    assert_eq!(expired_err.code, ErrorCode::AuthSessionExpired);
}

#[tokio::test]
async fn test_evidence_readonly_scan_output_exclusion_and_sha256_integrity() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let io = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();

    // Place runtime output root INSIDE temp evidence folder to prove FR-12.6 exclusion
    // skips nested case output directories during folder scans.
    let evidence_dir = tempdir().unwrap();
    let nested_runtime_root = evidence_dir.path().join("_case_runtime");

    let case = CaseService::create_case(
        pool,
        io.user.id,
        CreateCaseInput {
            crime_number: format!("CR/EVID/{}", short_id()),
            incident_date: NaiveDate::from_ymd_opt(2026, 6, 15).unwrap(),
            police_station: "Chennai CCB".to_string(),
            district: "Chennai".to_string(),
            description: "Synthetic evidence integrity and read-only scan test".to_string(),
        },
        &nested_runtime_root,
    )
    .await
    .unwrap();

    // FR-2.2: newly created case must have evidence_folder_path = None and valid output folder.
    assert!(case.evidence_folder_path.is_none());
    assert!(Path::new(&case.output_folder_path).is_dir());

    // Assigning output_folder_path itself as evidence folder must be rejected (FR-12.6).
    let self_assign_err = CaseService::assign_evidence_folder(
        pool,
        io.user.id,
        case.id,
        Path::new(&case.output_folder_path),
    )
    .await
    .unwrap_err();
    assert_eq!(self_assign_err.code, ErrorCode::EvidenceFolderInvalid);

    // Populate evidence folder with CSV, native PDF, scanned PDF, unsupported .bin,
    // and a file inside the excluded output_folder_path.
    let csv_path = evidence_dir.path().join("jio_cdr_suspect.csv");
    let native_pdf_path = evidence_dir.path().join("sbi_bank_statement.pdf");
    let scanned_pdf_path = evidence_dir.path().join("caf_scanned_doc.pdf");
    let bin_path = evidence_dir.path().join("raw_dump.bin");
    let excluded_file = Path::new(&case.output_folder_path).join("generated_report.csv");

    let csv_bytes = b"calling_number,called_number,call_timestamp,duration,call_type,imei\n9840011111,9840022222,2026-06-15T02:15:00+05:30,120,OUT,356789012345678\n";
    fs::write(&csv_path, csv_bytes).unwrap();
    write_native_text_pdf(
        &native_pdf_path,
        "State Bank Statement Account Number 30918273645 Narration UPI Debit Credit Balance IFSC SBIN0001",
    );
    write_scanned_pdf(&scanned_pdf_path);
    fs::write(&bin_path, [0x00, 0xFF, 0x13, 0x37, 0xDE, 0xAD]).unwrap();
    fs::write(&excluded_file, b"calling_number,called_number\n1,2\n").unwrap();

    // Record raw bytes and mtimes before scanning.
    let before_csv_bytes = fs::read(&csv_path).unwrap();
    let before_csv_mtime = fs::metadata(&csv_path).unwrap().modified().unwrap();
    let before_pdf_bytes = fs::read(&scanned_pdf_path).unwrap();
    let before_pdf_mtime = fs::metadata(&scanned_pdf_path).unwrap().modified().unwrap();

    let scan = CaseService::assign_evidence_folder(pool, io.user.id, case.id, evidence_dir.path())
        .await
        .unwrap();

    assert!(scan.excluded_output_folder_skipped);
    assert_eq!(scan.total_files, 4);
    assert_eq!(scan.ready_count, 2);
    assert_eq!(scan.needs_ocr_count, 1);
    assert_eq!(scan.unsupported_count, 1);
    assert!(
        !scan
            .files
            .iter()
            .any(|f| f.file_name == "generated_report.csv"),
        "Excluded output folder contents must never be scanned"
    );

    let csv_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "jio_cdr_suspect.csv")
        .unwrap();
    assert_eq!(csv_item.file_format, EvidenceFileFormat::Csv);
    assert_eq!(csv_item.detected_record_type, EvidenceRecordType::Cdr);
    assert_eq!(csv_item.status, EvidenceFileStatus::Ready);
    assert_eq!(csv_item.rows_imported, 0); // FR-3.3: NEVER auto-parsed!

    let native_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "sbi_bank_statement.pdf")
        .unwrap();
    assert_eq!(native_item.file_format, EvidenceFileFormat::PdfNative);
    assert_eq!(
        native_item.detected_record_type,
        EvidenceRecordType::BankStatement
    );
    assert_eq!(native_item.status, EvidenceFileStatus::Ready);

    let scanned_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "caf_scanned_doc.pdf")
        .unwrap();
    assert_eq!(scanned_item.file_format, EvidenceFileFormat::PdfScanned);
    assert_eq!(scanned_item.detected_record_type, EvidenceRecordType::Caf);
    assert_eq!(scanned_item.status, EvidenceFileStatus::NeedsOcr);
    assert!(scanned_item.skip_reason.is_some());

    let bin_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "raw_dump.bin")
        .unwrap();
    assert_eq!(bin_item.file_format, EvidenceFileFormat::Unsupported);
    assert_eq!(bin_item.status, EvidenceFileStatus::Unsupported);
    assert!(bin_item.skip_reason.is_some());

    // Original files' bytes and mtimes must be completely untouched.
    assert_eq!(fs::read(&csv_path).unwrap(), before_csv_bytes);
    assert_eq!(
        fs::metadata(&csv_path).unwrap().modified().unwrap(),
        before_csv_mtime
    );
    assert_eq!(fs::read(&scanned_pdf_path).unwrap(), before_pdf_bytes);
    assert_eq!(
        fs::metadata(&scanned_pdf_path).unwrap().modified().unwrap(),
        before_pdf_mtime
    );

    // Reclassification (FR-3.4) persists across re-scan.
    let reclassified = EvidenceScanner::reclassify_evidence_file(
        pool,
        io.user.id,
        case.id,
        csv_item.id,
        EvidenceRecordType::Ipdr,
    )
    .await
    .unwrap();
    assert_eq!(reclassified.confirmed_record_type, EvidenceRecordType::Ipdr);

    let rescan = EvidenceScanner::scan_case_folder(pool, io.user.id, case.id)
        .await
        .unwrap();
    let rescan_csv = rescan.files.iter().find(|f| f.id == csv_item.id).unwrap();
    assert_eq!(rescan_csv.confirmed_record_type, EvidenceRecordType::Ipdr);

    // Integrity check passes when files are unaltered.
    let verified_all = EvidenceScanner::verify_case_integrity(pool, io.user.id, case.id)
        .await
        .unwrap();
    assert_eq!(verified_all.len(), 4);
    assert!(verified_all.iter().all(|v| v.verified));

    // Tamper with CSV on disk and verify integrity check detects the SHA-256 mismatch!
    let mut tampered = before_csv_bytes.clone();
    tampered.extend_from_slice(b"#tampered\n");
    fs::write(&csv_path, tampered).unwrap();

    let after_tamper = EvidenceScanner::verify_case_integrity(pool, io.user.id, case.id)
        .await
        .unwrap();
    let csv_check = after_tamper
        .iter()
        .find(|v| v.evidence_file_id == csv_item.id)
        .unwrap();
    assert!(!csv_check.verified);
    assert!(csv_check.actual_sha256.is_some());
    assert_ne!(
        csv_check.actual_sha256.as_deref(),
        Some(csv_check.expected_sha256.as_str())
    );
    assert_eq!(
        after_tamper.iter().filter(|v| v.verified).count(),
        3,
        "Untampered files should still verify intact"
    );

    AuthService::logout(pool, &io.session_token).await.unwrap();
}

#[tokio::test]
async fn test_audit_log_append_only_trigger_hash_chain_and_exports() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let admin = AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
        .await
        .unwrap();

    let recorded = AuditService::record_event(
        pool,
        AuditEventInput::new(event_types::ANALYSIS_QUERY, &admin.user.username)
            .with_user(admin.user.id, admin.user.role)
            .with_details(serde_json::json!({
                "zKey": 1,
                "aKey": "chain-check"
            })),
    )
    .await
    .unwrap();
    assert!(!recorded.computer_name.is_empty());
    assert_eq!(recorded.entry_hash.len(), 64);

    // Direct SQL UPDATE must raise FR-13.2 violation via PostgreSQL trigger!
    let update_err = sqlx::query("UPDATE audit_logs SET username = 'tampered' WHERE id = $1")
        .bind(recorded.id)
        .execute(pool)
        .await
        .unwrap_err();
    assert!(
        update_err.to_string().contains("FR-13.2 violation"),
        "Unexpected UPDATE error: {update_err}"
    );
    let mapped_update: AppError = update_err.into();
    assert_eq!(mapped_update.code, ErrorCode::AuditAppendOnlyViolation);

    // Direct SQL DELETE must raise FR-13.2 violation via PostgreSQL trigger!
    let delete_err = sqlx::query("DELETE FROM audit_logs WHERE id = $1")
        .bind(recorded.id)
        .execute(pool)
        .await
        .unwrap_err();
    assert!(
        delete_err.to_string().contains("FR-13.2 violation"),
        "Unexpected DELETE error: {delete_err}"
    );
    let mapped_delete: AppError = delete_err.into();
    assert_eq!(mapped_delete.code, ErrorCode::AuditAppendOnlyViolation);

    // Verify full SHA-256 hash chain passes!
    let chain_report = AuditService::verify_hash_chain_detailed(pool)
        .await
        .unwrap();
    assert!(
        chain_report.verified,
        "Audit hash chain failed: {:?}",
        chain_report.reason
    );
    assert!(chain_report.checked_count >= 1);

    // Admin audit export in JSON and CSV formats.
    let export_dir = tempdir().unwrap();
    let json_export = AuditService::export_audit_logs(
        pool,
        &AuditQueryFilter {
            limit: Some(25),
            ..Default::default()
        },
        "JSON",
        export_dir.path(),
        &admin.user,
    )
    .await
    .unwrap();
    assert!(json_export.chain_verified);
    assert_eq!(json_export.format, "JSON");
    let (json_hash, _) = compute_file_sha256_readonly(Path::new(&json_export.export_path)).unwrap();
    assert_eq!(json_hash, json_export.sha256_hash);

    let csv_export = AuditService::export_audit_logs(
        pool,
        &AuditQueryFilter {
            limit: Some(25),
            ..Default::default()
        },
        "CSV",
        export_dir.path(),
        &admin.user,
    )
    .await
    .unwrap();
    assert!(csv_export.chain_verified);
    assert_eq!(csv_export.format, "CSV");
    let (csv_hash, _) = compute_file_sha256_readonly(Path::new(&csv_export.export_path)).unwrap();
    assert_eq!(csv_hash, csv_export.sha256_hash);

    // Hash chain remains valid after export events were appended.
    assert!(AuditService::verify_hash_chain(pool).await.unwrap());

    AuthService::logout(pool, &admin.session_token)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_case_isolation_between_officers() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let admin = AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
        .await
        .unwrap();
    let io1 = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();

    let io2_username = format!("io_coimbatore_{}", short_id());
    let io2_account = AuthService::create_user(
        pool,
        &admin.session_token,
        CreateUserInput {
            username: io2_username.clone(),
            full_name: "Inspector Coimbatore Cyber Crime".to_string(),
            badge_number: Some("TNCCW-IO-002".to_string()),
            role: UserRole::Io,
            password: "Officer2@123456".to_string(),
            inactivity_timeout_mins: Some(30),
        },
        &clock,
    )
    .await
    .unwrap();

    let runtime_dir = tempdir().unwrap();

    let case1 = CaseService::create_case(
        pool,
        io1.user.id,
        CreateCaseInput {
            crime_number: format!("CR/IO1/{}", short_id()),
            incident_date: NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            police_station: "Chennai Cyber".to_string(),
            district: "Chennai".to_string(),
            description: "IO1 private case".to_string(),
        },
        runtime_dir.path(),
    )
    .await
    .unwrap();

    let case2 = CaseService::create_case(
        pool,
        io2_account.id,
        CreateCaseInput {
            crime_number: format!("CR/IO2/{}", short_id()),
            incident_date: NaiveDate::from_ymd_opt(2026, 7, 2).unwrap(),
            police_station: "Coimbatore Cyber".to_string(),
            district: "Coimbatore".to_string(),
            description: "IO2 private case".to_string(),
        },
        runtime_dir.path(),
    )
    .await
    .unwrap();

    // List isolation: each IO sees only their own cases.
    let io1_cases = CaseService::list_cases(pool, io1.user.id).await.unwrap();
    assert!(io1_cases.iter().any(|c| c.id == case1.id));
    assert!(!io1_cases.iter().any(|c| c.id == case2.id));

    let io2_cases = CaseService::list_cases(pool, io2_account.id).await.unwrap();
    assert!(io2_cases.iter().any(|c| c.id == case2.id));
    assert!(!io2_cases.iter().any(|c| c.id == case1.id));

    // Cross-IO access must fail with NotFound and log AUTH_DENIED.
    let cross_get = CaseService::get_case(pool, io2_account.id, case1.id)
        .await
        .unwrap_err();
    assert_eq!(cross_get.code, ErrorCode::NotFound);

    let cross_update =
        CaseService::update_case_status(pool, io2_account.id, case1.id, CaseStatus::Closed)
            .await
            .unwrap_err();
    assert_eq!(cross_update.code, ErrorCode::NotFound);

    let cross_evidence = EvidenceScanner::list_evidence_files(pool, io2_account.id, case1.id)
        .await
        .unwrap_err();
    assert_eq!(cross_evidence.code, ErrorCode::NotFound);

    // Owner can update their own case cleanly.
    let updated =
        CaseService::update_case_status(pool, io1.user.id, case1.id, CaseStatus::InProgress)
            .await
            .unwrap();
    assert_eq!(updated.status, CaseStatus::InProgress);

    AuthService::logout(pool, &admin.session_token)
        .await
        .unwrap();
    AuthService::logout(pool, &io1.session_token).await.unwrap();
}

#[tokio::test]
async fn test_migration_idempotency_and_logical_backup_recovery() {
    let url = test_database_url();
    let db1 = CoreDb::connect_and_migrate(&url).await.unwrap();
    let user_count_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db1.pool())
        .await
        .unwrap();

    // Second connect_and_migrate must be completely idempotent (no duplicate seeded rows).
    let db2 = CoreDb::connect_and_migrate(&url).await.unwrap();
    let user_count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db2.pool())
        .await
        .unwrap();
    assert_eq!(user_count_before, user_count_after);

    let migrations_count = db2.reapply_migrations().await.unwrap();
    assert!(migrations_count >= 1);

    let health = db2.health_check().await.unwrap();
    assert!(health.healthy);
    assert!(health.loopback_only);
    assert!(health.audit_trigger_active);
    assert!(health.schema_migrations_applied >= 1);

    // Export logical metadata backup and verify integrity & zero password-hash leakage.
    let backup_dir = tempdir().unwrap();
    let backup = db2.export_logical_backup(backup_dir.path()).await.unwrap();
    assert_eq!(backup.sha256_hash.len(), 64);

    let raw_backup_text = fs::read_to_string(&backup.backup_path).unwrap();
    assert!(!raw_backup_text.contains("$2b$"));
    assert!(!raw_backup_text.contains(DEFAULT_ADMIN_PASSWORD));
    assert!(!raw_backup_text.contains(DEFAULT_IO_PASSWORD));

    let snapshot =
        CoreDb::verify_logical_backup(Path::new(&backup.backup_path), &backup.sha256_hash)
            .expect("Logical backup verification must succeed");
    assert_eq!(snapshot.database_name, health.database_name);
    assert!(!snapshot.applied_migrations.is_empty());
    assert!(!snapshot.users_metadata.is_empty());
    assert!(!snapshot.model_releases.is_empty());

    // Tampering with backup file must trigger EvidenceHashMismatch.
    let mut tampered = raw_backup_text;
    tampered.push_str("\n ");
    fs::write(&backup.backup_path, tampered).unwrap();

    let tamper_err =
        CoreDb::verify_logical_backup(Path::new(&backup.backup_path), &backup.sha256_hash)
            .unwrap_err();
    assert_eq!(tamper_err.code, ErrorCode::EvidenceHashMismatch);
}

#[tokio::test]
async fn test_anonymised_export_redacts_all_pii_fields() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let admin = AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
        .await
        .unwrap();
    let io = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();

    let tmp = tempdir().unwrap();
    let crime_no = format!("CR/ANON/{}", short_id());
    let case = CaseService::create_case(
        pool,
        io.user.id,
        CreateCaseInput {
            crime_number: crime_no.clone(),
            incident_date: NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(),
            police_station: "Madurai Cyber Station".to_string(),
            district: "Madurai".to_string(),
            description: "Fraud complaint filed by Arjun Sundaram phone 9840012345".to_string(),
        },
        tmp.path(),
    )
    .await
    .unwrap();

    // Seed synthetic evidence_file and parsed telecom/bank records containing synthetic PII.
    let ev_file_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO evidence_files (
            case_id, file_name, relative_path, absolute_path, file_size_bytes,
            sha256_hash, file_format, detected_record_type, confirmed_record_type, status
        )
        VALUES ($1, 'CDR_9840012345_Arjun.csv', 'CDR_9840012345_Arjun.csv', 'D:\synthetic\CDR_9840012345_Arjun.csv',
                1024, $2, 'CSV', 'CDR', 'CDR', 'PARSED')
        RETURNING id
        "#,
    )
    .bind(case.id)
    .bind("a".repeat(64))
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO cdr_records (
            case_id, evidence_file_id, source_row_number, calling_number, called_number,
            call_timestamp, duration_seconds, call_type, imei, raw_calling_number, raw_called_number
        )
        VALUES ($1, $2, 1, '9840012345', '9840054321', NOW(), 185, 'OUT', '356789012345678', '+919840012345', '9840054321')
        "#,
    )
    .bind(case.id)
    .bind(ev_file_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO ipdr_records (
            case_id, evidence_file_id, source_row_number, subscriber_number, source_ip,
            destination_ip, public_ip, nat_type, session_start
        )
        VALUES ($1, $2, 1, '9840012345', '10.12.34.56', '103.21.58.192', '49.205.12.88', 'IPV4_CGNAT', NOW())
        "#,
    )
    .bind(case.id)
    .bind(ev_file_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO caf_records (
            case_id, evidence_file_id, source_row_or_page, phone_number, subscriber_name,
            father_or_spouse_name, date_of_birth, address, id_type, id_number, sim_iccid
        )
        VALUES ($1, $2, 'Row 1', '9840012345', 'Arjun Sundaram', 'Sundaram Pillai',
                '1990-04-12', '42 Mount Road, T Nagar, Chennai 600017', 'PAN', 'ABCDE1234F', '8991000900123456789')
        "#,
    )
    .bind(case.id)
    .bind(ev_file_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO bank_transactions (
            case_id, evidence_file_id, source_row_or_page, account_number, bank_name,
            txn_date, narration, debit_amount, credit_amount, balance_amount, mode,
            counterparty, reference_number
        )
        VALUES ($1, $2, 'Row 1', '30918273645', 'SBI', NOW(),
                'UPI/DR/9840012345/Arjun Sundaram/SBIN0001234', 50000.00, NULL, 12500.00, 'UPI',
                'Meenakshi Traders', 'UTR998877665544')
        "#,
    )
    .bind(case.id)
    .bind(ev_file_id)
    .execute(pool)
    .await
    .unwrap();

    let export_dir = tempdir().unwrap();
    let result = AuditService::export_anonymised_cases(
        pool,
        Some(&[case.id]),
        export_dir.path(),
        &admin.user,
    )
    .await
    .unwrap();

    assert_eq!(result.case_count, 1);
    assert!(result.redacted_field_count >= 15);
    let (file_hash, _) = compute_file_sha256_readonly(Path::new(&result.export_path)).unwrap();
    assert_eq!(file_hash, result.sha256_hash);

    let exported_json = fs::read_to_string(&result.export_path).unwrap();

    // Confirm ZERO PII appears anywhere in exported JSON.
    let forbidden_pii = [
        "9840012345",
        "9840054321",
        "Arjun Sundaram",
        "Sundaram Pillai",
        "42 Mount Road",
        "T Nagar",
        "ABCDE1234F",
        "30918273645",
        "Meenakshi Traders",
        "SBIN0001234",
        "UTR998877665544",
        "103.21.58.192",
        "49.205.12.88",
        "356789012345678",
        "8991000900123456789",
        "Madurai Cyber Station",
        &crime_no,
    ];
    for pii in forbidden_pii {
        assert!(
            !exported_json.contains(pii),
            "Anonymised export leaked PII token: {pii}"
        );
    }

    // Confirm deterministic pseudonymous tokens ARE present.
    assert!(exported_json.contains("[REDACTED_PHONE_01]"));
    assert!(exported_json.contains("[REDACTED_NAME_01]"));
    assert!(exported_json.contains("[REDACTED_ADDRESS_01]"));
    assert!(exported_json.contains("[REDACTED_ID_01]"));
    assert!(exported_json.contains("[REDACTED_ACCOUNT_01]"));
    assert!(exported_json.contains("[REDACTED_NARRATION_01]"));

    // Hash chain still intact after ANONYMISED_EXPORT audit event.
    assert!(AuditService::verify_hash_chain(pool).await.unwrap());

    AuthService::logout(pool, &admin.session_token)
        .await
        .unwrap();
    AuthService::logout(pool, &io.session_token).await.unwrap();
}

#[tokio::test]
async fn test_scanner_handles_xlsx_images_corrupt_pdf_and_model_release_rbac() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .unwrap();
    let pool = db.pool();
    let clock = SystemClock;

    let admin = AuthService::login(pool, DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD, &clock)
        .await
        .unwrap();
    let io = AuthService::login(pool, DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD, &clock)
        .await
        .unwrap();

    // IO cannot register AI models; Admin can (non-activating test release).
    let io_model_err = register_model_release(
        pool,
        RegisterModelReleaseInput {
            model_name: format!("test-model-{}", short_id()),
            version: "v0.1.0".to_string(),
            provider: "OLLAMA".to_string(),
            license: "Apache-2.0".to_string(),
            sha256_hash: "b".repeat(64),
            endpoint_url: None,
            num_ctx: Some(4096),
            supports_tools: Some(true),
            supports_think_disable: Some(true),
            activate: false,
        },
        &io.user,
    )
    .await
    .unwrap_err();
    assert_eq!(io_model_err.code, ErrorCode::AuthForbiddenRole);

    let registered = register_model_release(
        pool,
        RegisterModelReleaseInput {
            model_name: format!("bonsai-test-{}", short_id()),
            version: "v0.1.0".to_string(),
            provider: "OLLAMA".to_string(),
            license: "Apache-2.0".to_string(),
            sha256_hash: "c".repeat(64),
            endpoint_url: Some("http://127.0.0.1:11434".to_string()),
            num_ctx: Some(8192),
            supports_tools: Some(true),
            supports_think_disable: Some(true),
            activate: false,
        },
        &admin.user,
    )
    .await
    .unwrap();
    assert_eq!(registered.provider, "OLLAMA");
    assert!(!registered.is_active);

    // Build an evidence folder with valid XLSX, PNG image, and corrupted PDF.
    let runtime_dir = tempdir().unwrap();
    let ev_dir = tempdir().unwrap();

    let xlsx_path = ev_dir.path().join("airtel_cdr_export.xlsx");
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    sheet.write_string(0, 0, "calling_number").unwrap();
    sheet.write_string(0, 1, "called_number").unwrap();
    sheet.write_string(0, 2, "call_type").unwrap();
    sheet.write_string(0, 3, "duration").unwrap();
    sheet.write_string(0, 4, "imei").unwrap();
    sheet.write_string(1, 0, "9840011111").unwrap();
    sheet.write_string(1, 1, "9840022222").unwrap();
    sheet.write_string(1, 2, "OUT").unwrap();
    sheet.write_number(1, 3, 60.0).unwrap();
    sheet.write_string(1, 4, "356789012345678").unwrap();
    wb.save(&xlsx_path).unwrap();

    let png_path = ev_dir.path().join("caf_scan_page1.png");
    fs::write(&png_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();

    let corrupt_pdf_path = ev_dir.path().join("corrupt_statement.pdf");
    fs::write(&corrupt_pdf_path, b"%PDF-1.4\nNOT_A_VALID_PDF_BODY").unwrap();

    let case = CaseService::create_case(
        pool,
        io.user.id,
        CreateCaseInput {
            crime_number: format!("CR/XLSX/{}", short_id()),
            incident_date: NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
            police_station: "Trichy Cyber".to_string(),
            district: "Tiruchirappalli".to_string(),
            description: "Mixed XLSX, PNG, and corrupt PDF scan resilience test".to_string(),
        },
        runtime_dir.path(),
    )
    .await
    .unwrap();

    let scan = CaseService::assign_evidence_folder(pool, io.user.id, case.id, ev_dir.path())
        .await
        .unwrap();
    assert_eq!(scan.total_files, 3);
    assert_eq!(scan.ready_count, 1);
    assert_eq!(scan.needs_ocr_count, 1);
    assert_eq!(scan.unsupported_count, 1);

    let xlsx_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "airtel_cdr_export.xlsx")
        .unwrap();
    assert_eq!(xlsx_item.file_format, EvidenceFileFormat::Xlsx);
    assert_eq!(xlsx_item.detected_record_type, EvidenceRecordType::Cdr);
    assert_eq!(xlsx_item.status, EvidenceFileStatus::Ready);

    let png_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "caf_scan_page1.png")
        .unwrap();
    assert_eq!(png_item.file_format, EvidenceFileFormat::Image);
    assert_eq!(png_item.status, EvidenceFileStatus::NeedsOcr);

    let corrupt_item = scan
        .files
        .iter()
        .find(|f| f.file_name == "corrupt_statement.pdf")
        .unwrap();
    assert_eq!(corrupt_item.file_format, EvidenceFileFormat::Unsupported);
    assert_eq!(corrupt_item.status, EvidenceFileStatus::Unsupported);
    assert!(corrupt_item.skip_reason.is_some());

    AuthService::logout(pool, &admin.session_token)
        .await
        .unwrap();
    AuthService::logout(pool, &io.session_token).await.unwrap();
}
