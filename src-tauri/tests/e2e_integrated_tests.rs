//! Phase 4.1 End-to-End Integrated Backend Verification Suite.
//! Exercises ALL 4 merged modules through `AppState` (exact IPC command paths)
//! against real localhost-only PostgreSQL 17 (`thadayam_main`).

use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use chrono::NaiveDate;
use tempfile::TempDir;

use thadayam_desk_lib::analysis::{
    BankQueryFilter, CafQueryFilter, CdrQueryFilter, IpdrQueryFilter,
};
use thadayam_desk_lib::audit::AuditService;
use thadayam_desk_lib::auth::MockClock;
use thadayam_desk_lib::commands::AppState;
use thadayam_desk_lib::contracts::{
    AuditQueryFilter, CreateCaseInput, GenerateDocumentInput, GenerateDocumentResult,
    SendChatRequest, MANDATORY_LEGAL_ADVISORY_DISCLAIMER, MANDATORY_REPORT_DISCLAIMER,
};
use thadayam_desk_lib::db::{
    CoreDb, DEFAULT_ADMIN_PASSWORD, DEFAULT_ADMIN_USERNAME, DEFAULT_IO_PASSWORD,
    DEFAULT_IO_USERNAME,
};
use thadayam_desk_lib::error::ErrorCode;
use thadayam_desk_lib::fixtures::SyntheticCaseFixture;
use thadayam_desk_lib::llm::MockLlmProvider;

fn test_database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/thadayam_main".to_string()
    })
}

#[tokio::test]
async fn test_full_end_to_end_investigation_lifecycle_and_restart_recovery() {
    let db_url = test_database_url();
    let db = CoreDb::connect_and_migrate(&db_url)
        .await
        .expect("connect_and_migrate on localhost Postgres");
    let clock = Arc::new(MockClock::now_utc());
    let llm = Arc::new(MockLlmProvider::new());

    let tmp_runtime = TempDir::new().expect("temp runtime dir");
    let tmp_fixtures = TempDir::new().expect("temp fixtures dir");

    let state = AppState::from_parts(
        db.clone(),
        clock.clone(),
        llm.clone(),
        tmp_runtime.path().to_path_buf(),
    );

    // 1. Authenticate IO and Admin via bcrypt
    let io_session = state
        .exec_auth_login(DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD)
        .await
        .expect("IO login succeeds");
    let admin_session = state
        .exec_auth_login(DEFAULT_ADMIN_USERNAME, DEFAULT_ADMIN_PASSWORD)
        .await
        .expect("Admin login succeeds");

    // 2. Backend RBAC enforcement (FR-1.3): Admin strictly blocked from IO investigation commands
    let unique_suffix = uuid::Uuid::new_v4().simple().to_string();
    let crime_a = format!("Cr.No. E2E-A-{}/2026", &unique_suffix[..6]);
    let crime_b = format!("Cr.No. E2E-B-{}/2026", &unique_suffix[..6]);

    let admin_case_err = state
        .exec_case_create(
            &admin_session.session_token,
            CreateCaseInput {
                crime_number: format!("Cr.No. ILLEGAL-{}", &unique_suffix[..6]),
                incident_date: NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
                police_station: "Chennai Cyber PS".into(),
                district: "Chennai".into(),
                description: "Should be denied".into(),
            },
        )
        .await
        .expect_err("Admin must be forbidden from case_create");
    assert_eq!(admin_case_err.code, ErrorCode::AuthForbiddenRole);

    // IO strictly blocked from Admin audit query
    let io_audit_err = state
        .exec_admin_query_audit_logs(&io_session.session_token, AuditQueryFilter::default())
        .await
        .expect_err("IO must be forbidden from admin_query_audit_logs");
    assert_eq!(io_audit_err.code, ErrorCode::AuthForbiddenRole);

    // 3. Generate synthetic Case A & Case B evidence folders (zero real PII)
    let fixture = SyntheticCaseFixture::generate_into(tmp_fixtures.path())
        .expect("generate synthetic multi-operator/multi-bank fixture");
    let orig_jio_bytes = fs::read(&fixture.case_a.jio_cdr_csv).expect("read original Jio CDR");

    // 4. Create Case A and Case B (FR-2.1, FR-2.2: no folder auto-assigned)
    let case_a = state
        .exec_case_create(
            &io_session.session_token,
            CreateCaseInput {
                crime_number: crime_a.clone(),
                incident_date: NaiveDate::from_ymd_opt(2026, 9, 14).unwrap(),
                police_station: "Chennai Cyber Crime PS".into(),
                district: "Chennai".into(),
                description: "Synthetic UPI phishing & call-forwarding E2E test case A.".into(),
            },
        )
        .await
        .expect("create Case A");
    assert!(case_a.evidence_folder_path.is_none());

    let case_b = state
        .exec_case_create(
            &io_session.session_token,
            CreateCaseInput {
                crime_number: crime_b.clone(),
                incident_date: NaiveDate::from_ymd_opt(2026, 9, 20).unwrap(),
                police_station: "Coimbatore Cyber Crime PS".into(),
                district: "Coimbatore".into(),
                description: "Synthetic linked case B sharing suspect phone/IMEI/IP.".into(),
            },
        )
        .await
        .expect("create Case B");

    // 5. Manually assign evidence folders -> read-only SHA-256 scan (FR-3.1..3.5, FR-4.1..4.2)
    let scan_a = state
        .exec_case_assign_folder(
            &io_session.session_token,
            case_a.id,
            fixture.case_a_dir.to_str().unwrap(),
        )
        .await
        .expect("assign & scan Case A folder");
    assert!(scan_a.total_files >= 6);
    assert!(scan_a.ready_count >= 5);

    let scan_b = state
        .exec_case_assign_folder(
            &io_session.session_token,
            case_b.id,
            fixture.case_b_dir.to_str().unwrap(),
        )
        .await
        .expect("assign & scan Case B folder");
    assert!(scan_b.ready_count >= 2);

    // Verify Admin still blocked from parsing & chatting against real Case A
    let admin_parse_err = state
        .exec_evidence_parse_selected(
            &admin_session.session_token,
            case_a.id,
            scan_a.files.iter().map(|f| f.id).collect(),
        )
        .await
        .expect_err("Admin must be blocked from evidence_parse_selected");
    assert_eq!(admin_parse_err.code, ErrorCode::AuthForbiddenRole);

    let admin_chat_err = state
        .exec_chat_send_message(
            &admin_session.session_token,
            SendChatRequest {
                case_id: case_a.id,
                message: "Unauthorized admin chat".into(),
                preferred_language: None,
                request_id: None,
            },
            None,
        )
        .await
        .expect_err("Admin must be blocked from chat_send_message");
    assert_eq!(admin_chat_err.code, ErrorCode::AuthForbiddenRole);

    // 6. Selective parsing of READY files in Case A and Case B (FR-3.3, FR-5.1..5.6)
    let ready_a_ids: Vec<_> = scan_a
        .files
        .iter()
        .filter(|f| f.status == thadayam_desk_lib::contracts::EvidenceFileStatus::Ready)
        .map(|f| f.id)
        .collect();
    let parse_a = state
        .exec_evidence_parse_selected(&io_session.session_token, case_a.id, ready_a_ids)
        .await
        .expect("parse Case A selected files");
    assert!(parse_a.total_rows_imported > 10);
    assert!(
        parse_a.total_rows_rejected > 0,
        "Malformed rows must be explicitly reported, never silently dropped"
    );

    let ready_b_ids: Vec<_> = scan_b
        .files
        .iter()
        .filter(|f| f.status == thadayam_desk_lib::contracts::EvidenceFileStatus::Ready)
        .map(|f| f.id)
        .collect();
    let parse_b = state
        .exec_evidence_parse_selected(&io_session.session_token, case_b.id, ready_b_ids)
        .await
        .expect("parse Case B selected files");
    assert!(parse_b.total_rows_imported > 0);

    // Confirm original evidence file is 100% unaltered byte-for-byte & integrity check passes
    assert_eq!(
        fs::read(&fixture.case_a.jio_cdr_csv).unwrap(),
        orig_jio_bytes
    );
    let integrity_a = state
        .exec_evidence_verify_integrity(&io_session.session_token, case_a.id)
        .await
        .expect("verify integrity");
    assert!(!integrity_a.is_empty());
    assert!(integrity_a.iter().all(|i| i.verified));

    // 7. Query all 4 parsed tables + provenance inspection + deterministic patterns + cross-case links
    let cdrs = state
        .exec_records_query_cdr(
            &io_session.session_token,
            case_a.id,
            CdrQueryFilter::default(),
        )
        .await
        .expect("query CDR");
    let ipdrs = state
        .exec_records_query_ipdr(
            &io_session.session_token,
            case_a.id,
            IpdrQueryFilter::default(),
        )
        .await
        .expect("query IPDR");
    let cafs = state
        .exec_records_query_caf(
            &io_session.session_token,
            case_a.id,
            CafQueryFilter::default(),
        )
        .await
        .expect("query CAF");
    let banks = state
        .exec_records_query_bank(
            &io_session.session_token,
            case_a.id,
            BankQueryFilter::default(),
        )
        .await
        .expect("query Bank");

    assert!(cdrs.total > 0);
    assert!(ipdrs.total > 0);
    assert!(cafs.total > 0);
    assert!(banks.total > 0);

    let inspected = state
        .exec_evidence_inspect_source(
            &io_session.session_token,
            case_a.id,
            "cdr_records",
            cdrs.rows[0].id,
        )
        .await
        .expect("inspect exact source row provenance");
    assert_eq!(inspected.citation.sha256_hash.len(), 64);

    let patterns = state
        .exec_analysis_detect_patterns(&io_session.session_token, case_a.id, Some(30))
        .await
        .expect("detect patterns");
    assert!(!patterns.is_empty());
    assert!(patterns.iter().all(|p| !p.citations.is_empty()));

    let cross_links = state
        .exec_analysis_cross_case_links(&io_session.session_token, case_a.id)
        .await
        .expect("cross-case links");
    assert!(
        !cross_links.is_empty(),
        "Shared suspect indicators between Case A and Case B must surface"
    );

    // 8. Bilingual Case-Isolated Chat + Citation Enforcement + Refusal + On-Demand Legal Advisory
    let chat_en = state
        .exec_chat_send_message(
            &io_session.session_token,
            SendChatRequest {
                case_id: case_a.id,
                message: "Summarize case evidence and night calls.".into(),
                preferred_language: Some("en".into()),
                request_id: None,
            },
            None,
        )
        .await
        .expect("chat EN");
    assert!(!chat_en.is_legal_advisory);
    assert!(!chat_en.citations.is_empty());

    let chat_ta = state
        .exec_chat_send_message(
            &io_session.session_token,
            SendChatRequest {
                case_id: case_a.id,
                message: "night calls 2-4 am காட்டு".into(),
                preferred_language: Some("ta-en".into()),
                request_id: None,
            },
            None,
        )
        .await
        .expect("chat Tanglish");
    assert!(!chat_ta.is_legal_advisory);

    let chat_refusal = state
        .exec_chat_send_message(
            &io_session.session_token,
            SendChatRequest {
                case_id: case_a.id,
                message: "Show CDR details for 7000111222".into(),
                preferred_language: Some("en".into()),
                request_id: None,
            },
            None,
        )
        .await
        .expect("chat refusal");
    assert!(chat_refusal.is_refusal);

    let chat_legal = state
        .exec_chat_send_message(
            &io_session.session_token,
            SendChatRequest {
                case_id: case_a.id,
                message: "What applicable IT Act, BNS, and BSA 2023 legal sections apply?".into(),
                preferred_language: Some("en".into()),
                request_id: None,
            },
            None,
        )
        .await
        .expect("chat explicit legal advisory");
    assert!(chat_legal.is_legal_advisory);
    assert!(chat_legal
        .content
        .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER));

    // Confirm Case B chat history is strictly empty (FR-11.3 case memory isolation)
    let case_b_history = state
        .exec_chat_get_history(&io_session.session_token, case_b.id)
        .await
        .expect("Case B history");
    assert!(case_b_history.is_empty());

    // 9. Document Generation: REPORT (with disclaimer & hashes) vs LETTER & EMAIL_DRAFT (without) + v1/v2 versioning
    let templates = state
        .exec_doc_list_templates(&io_session.session_token)
        .await
        .expect("list seeded templates");
    let report_tpl = templates
        .iter()
        .find(|t| t.category == "REPORT")
        .expect("built-in REPORT template");
    let email_tpl = templates
        .iter()
        .find(|t| t.category == "EMAIL_DRAFT")
        .expect("built-in EMAIL_DRAFT template");

    let mut report_overrides = HashMap::new();
    for ph in &report_tpl.placeholders {
        report_overrides.insert(
            ph.clone(),
            format!("Verified value for {ph} in {}", case_a.crime_number),
        );
    }

    let rpt_v1 = state
        .exec_doc_generate(
            &io_session.session_token,
            GenerateDocumentInput {
                case_id: case_a.id,
                template_id: Some(report_tpl.id),
                ad_hoc_template_name: None,
                ad_hoc_template_body: None,
                category: "REPORT".into(),
                formats: vec!["DOCX".into(), "PDF".into()],
                title: "Integrated_E2E_Report".into(),
                field_overrides: report_overrides.clone(),
                source_file_ids: None,
            },
        )
        .await
        .expect("generate REPORT v1");
    let docs_v1 = match rpt_v1 {
        GenerateDocumentResult::Generated { documents } => documents,
        other => panic!("Expected Generated, got {other:?}"),
    };
    assert_eq!(docs_v1.len(), 2);
    for d in &docs_v1 {
        assert_eq!(d.version, 1);
        assert!(d.disclaimer_included);
        assert!(d.preview_text.contains(MANDATORY_REPORT_DISCLAIMER));
        assert!(!d.source_file_hashes.is_empty());
        assert!(std::path::Path::new(&d.file_path).exists());
    }

    // Regenerate -> v2 created without overwriting v1 (FR-4.4)
    let rpt_v2 = state
        .exec_doc_generate(
            &io_session.session_token,
            GenerateDocumentInput {
                case_id: case_a.id,
                template_id: Some(report_tpl.id),
                ad_hoc_template_name: None,
                ad_hoc_template_body: None,
                category: "REPORT".into(),
                formats: vec!["DOCX".into()],
                title: "Integrated_E2E_Report".into(),
                field_overrides: report_overrides,
                source_file_ids: None,
            },
        )
        .await
        .expect("generate REPORT v2");
    let docs_v2 = match rpt_v2 {
        GenerateDocumentResult::Generated { documents } => documents,
        other => panic!("Expected Generated v2, got {other:?}"),
    };
    assert_eq!(docs_v2[0].version, 2);
    assert!(std::path::Path::new(&docs_v1[0].file_path).exists());
    assert!(std::path::Path::new(&docs_v2[0].file_path).exists());

    // Email Draft (TXT only, omits source hashes & report disclaimer per FR-4.3)
    let mut email_overrides = HashMap::new();
    for ph in &email_tpl.placeholders {
        email_overrides.insert(ph.clone(), format!("EmailField-{ph}"));
    }
    let email_res = state
        .exec_doc_generate(
            &io_session.session_token,
            GenerateDocumentInput {
                case_id: case_a.id,
                template_id: Some(email_tpl.id),
                ad_hoc_template_name: None,
                ad_hoc_template_body: None,
                category: "EMAIL_DRAFT".into(),
                formats: vec!["TXT".into()],
                title: "Bank_Freeze_Email_Draft".into(),
                field_overrides: email_overrides,
                source_file_ids: None,
            },
        )
        .await
        .expect("generate EMAIL_DRAFT");
    let email_docs = match email_res {
        GenerateDocumentResult::Generated { documents } => documents,
        other => panic!("Expected Generated email, got {other:?}"),
    };
    assert!(!email_docs[0].disclaimer_included);
    assert!(email_docs[0].source_file_hashes.is_empty());
    assert!(!email_docs[0]
        .preview_text
        .contains(MANDATORY_REPORT_DISCLAIMER));

    // 10. Unified Append-Only Audit Chain Verification & Admin Exports (FR-13.1..13.3, FR-15.6)
    let audit_res = state
        .exec_admin_query_audit_logs(&admin_session.session_token, AuditQueryFilter::default())
        .await
        .expect("Admin queries audit log");
    assert!(
        audit_res.chain_verified,
        "Unified SHA-256 audit hash chain MUST verify cleanly across all 4 modules!"
    );

    let anon_res = state
        .exec_admin_export_anonymised_data(&admin_session.session_token, Some(vec![case_a.id]))
        .await
        .expect("Admin anonymised export");
    assert_eq!(anon_res.case_count, 1);
    assert!(anon_res.redacted_field_count > 0);

    // 11. Simulate Application Restart & Data Recovery (reconnect fresh CoreDb pool)
    drop(state);
    drop(db);

    let recovered_db = CoreDb::connect_and_migrate(&db_url)
        .await
        .expect("reconnect after simulated restart");
    assert!(
        AuditService::verify_hash_chain(recovered_db.pool())
            .await
            .expect("verify chain after restart"),
        "Audit hash chain must remain valid across app restart"
    );

    let recovered_state =
        AppState::from_parts(recovered_db, clock, llm, tmp_runtime.path().to_path_buf());
    let recovered_history = recovered_state
        .exec_chat_get_history(&io_session.session_token, case_a.id)
        .await
        .expect("restore Case A chat history after restart");
    assert_eq!(recovered_history.len(), 8); // 4 user turns + 4 assistant turns

    let recovered_docs = recovered_state
        .exec_doc_list_generated(&io_session.session_token, case_a.id)
        .await
        .expect("restore generated docs after restart");
    assert_eq!(recovered_docs.len(), 4); // v1 DOCX, v1 PDF, v2 DOCX, email TXT
}
