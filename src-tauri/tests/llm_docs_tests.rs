//! Integration tests for Agent 4 (`llm-docs`) running against isolated PostgreSQL DB `app_wt_llm`.
//! Covers bilingual LLM synthesis, follow-up & cross-case isolation, missing-data refusals,
//! legal advisory guardrails, OCR disclosures, Ollama loopback security & streaming,
//! reusable templates + MissingFields validation, and FR-4.3 / FR-4.4 / FR-12.6 DOCX/PDF/TXT generation.

use chrono::{NaiveDate, TimeZone, Utc};
use lopdf::Document as PdfDocument;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;
use zip::ZipArchive;

use thadayam_desk_lib::contracts::{
    GenerateDocumentInput, GenerateDocumentResult, SaveTemplateInput, SendChatRequest, UserRole,
    MANDATORY_LEGAL_ADVISORY_DISCLAIMER, MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
    MANDATORY_REPORT_DISCLAIMER,
};
use thadayam_desk_lib::documents::{DocumentActor, DocumentGenerator};
use thadayam_desk_lib::error::ErrorCode;
use thadayam_desk_lib::llm::{
    ChatActor, ChatOrchestrator, LlmRequest, LlmService, LlmToolCatalog, MockLlmProvider,
    OllamaConfig, OllamaLlmProvider, SupportedLanguage,
};
use thadayam_desk_lib::templates::{list_templates, save_template};

async fn connect_test_db() -> PgPool {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/app_wt_llm".into()
    });
    PgPool::connect(&url)
        .await
        .expect("connect to isolated app_wt_llm database")
}

struct SeededCaseFixture {
    case_id: Uuid,
    crime_number: String,
    cdr_file_id: Uuid,
    cdr_file_name: String,
    cdr_file_hash: String,
    bank_file_id: Uuid,
    bank_file_name: String,
    bank_file_hash: String,
    ocr_file_id: Uuid,
    _temp_dir: TempDir,
    evidence_dir: String,
    output_dir: String,
}

async fn seed_user(pool: &PgPool) -> (Uuid, String) {
    let user_id = Uuid::new_v4();
    let username = format!("io_{}", &user_id.simple().to_string()[..10]);
    sqlx::query(
        r#"
        INSERT INTO users (id, username, full_name, badge_number, role, password_hash)
        VALUES ($1, $2, 'Inspector Karthik Subramanian', 'TN-CCW-409', 'IO', '$2b$12$abcdefghijklmnopqrstuv')
        "#,
    )
    .bind(user_id)
    .bind(&username)
    .execute(pool)
    .await
    .expect("seed IO user");
    (user_id, username)
}

async fn seed_rich_case(pool: &PgPool, user_id: Uuid, label: &str) -> SeededCaseFixture {
    let temp_dir = TempDir::new().expect("create temp workspace dir");
    let evidence_path = temp_dir.path().join("evidence");
    let output_path = temp_dir.path().join("outputs");
    std::fs::create_dir_all(&evidence_path).unwrap();
    std::fs::create_dir_all(&output_path).unwrap();

    let evidence_dir = evidence_path.to_string_lossy().to_string();
    let output_dir = output_path.to_string_lossy().to_string();

    let case_id = Uuid::new_v4();
    let short_id = &case_id.simple().to_string()[..6];
    let crime_number = format!("CR/2026/{label}/{short_id}");

    sqlx::query(
        r#"
        INSERT INTO cases (
            id, owner_user_id, crime_number, incident_date, police_station,
            district, description, status, evidence_folder_path, output_folder_path
        )
        VALUES ($1, $2, $3, $4, 'Cyber Crime PS', 'Chennai',
                'Suspected UPI impersonation and mule account layering.', 'IN_PROGRESS', $5, $6)
        "#,
    )
    .bind(case_id)
    .bind(user_id)
    .bind(&crime_number)
    .bind(NaiveDate::from_ymd_opt(2026, 2, 14).unwrap())
    .bind(&evidence_dir)
    .bind(&output_dir)
    .execute(pool)
    .await
    .expect("seed case");

    let cdr_file_id = Uuid::new_v4();
    let cdr_file_name = "airtel_cdr_feb2026.csv".to_string();
    let cdr_file_hash =
        "1111111111111111111111111111111111111111111111111111111111111111".to_string();

    let bank_file_id = Uuid::new_v4();
    let bank_file_name = "sbi_statement_feb2026.csv".to_string();
    let bank_file_hash =
        "2222222222222222222222222222222222222222222222222222222222222222".to_string();

    let ocr_file_id = Uuid::new_v4();
    let ocr_file_name = "scanned_kyc_slip.pdf".to_string();
    let ocr_file_hash =
        "3333333333333333333333333333333333333333333333333333333333333333".to_string();

    let pending_file_id = Uuid::new_v4();
    let pending_file_hash =
        "4444444444444444444444444444444444444444444444444444444444444444".to_string();

    for (fid, fname, fhash, fmt, rtype, status, rows) in [
        (
            cdr_file_id,
            cdr_file_name.as_str(),
            cdr_file_hash.as_str(),
            "CSV",
            "CDR",
            "PARSED",
            3,
        ),
        (
            bank_file_id,
            bank_file_name.as_str(),
            bank_file_hash.as_str(),
            "CSV",
            "BANK_STATEMENT",
            "PARSED",
            2,
        ),
        (
            ocr_file_id,
            ocr_file_name.as_str(),
            ocr_file_hash.as_str(),
            "PDF_SCANNED",
            "CAF",
            "OCR_DONE",
            1,
        ),
        (
            pending_file_id,
            "tower_dump_pending.pdf",
            pending_file_hash.as_str(),
            "PDF_SCANNED",
            "OTHER",
            "NEEDS_OCR",
            0,
        ),
    ] {
        sqlx::query(
            r#"
            INSERT INTO evidence_files (
                id, case_id, file_name, relative_path, absolute_path, file_size_bytes,
                sha256_hash, file_format, detected_record_type, confirmed_record_type,
                status, rows_read, rows_imported, rows_rejected
            )
            VALUES ($1, $2, $3, $3, $4, 4096, $5, $6, $7, $7, $8, $9, $9, 0)
            "#,
        )
        .bind(fid)
        .bind(case_id)
        .bind(fname)
        .bind(format!("{evidence_dir}/{fname}"))
        .bind(fhash)
        .bind(fmt)
        .bind(rtype)
        .bind(status)
        .bind(rows)
        .execute(pool)
        .await
        .expect("seed evidence file");
    }

    // Seed CDR records spanning January 2026 ("last month") and February 2026 (including a night call at 23:40 IST = 18:10 UTC)
    let feb_night = Utc.with_ymd_and_hms(2026, 2, 14, 18, 10, 0).unwrap();
    let feb_day = Utc.with_ymd_and_hms(2026, 2, 14, 7, 30, 0).unwrap();
    let jan_prev_month = Utc.with_ymd_and_hms(2026, 1, 19, 10, 15, 0).unwrap();

    for (row_num, calling, called, ts, dur, ctype, tower) in [
        (
            12,
            "9876543210",
            "9840112233",
            feb_night,
            245,
            "OUT",
            "T Nagar Tower 14",
        ),
        (
            15,
            "9876543210",
            "9840112233",
            feb_day,
            90,
            "OUT",
            "Adyar Tower 03",
        ),
        (
            28,
            "9876543210",
            "9444001122",
            jan_prev_month,
            310,
            "IN",
            "Guindy Tower 09",
        ),
    ] {
        sqlx::query(
            r#"
            INSERT INTO cdr_records (
                case_id, evidence_file_id, source_row_number, calling_number, called_number,
                call_timestamp, duration_seconds, call_type, imei, tower_location, operator,
                raw_calling_number, raw_called_number
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, '356938035643809', $9, 'Airtel', $4, $5)
            "#,
        )
        .bind(case_id)
        .bind(cdr_file_id)
        .bind(row_num)
        .bind(calling)
        .bind(called)
        .bind(ts)
        .bind(dur)
        .bind(ctype)
        .bind(tower)
        .execute(pool)
        .await
        .expect("seed cdr");
    }

    // Seed CAF for 9876543210 (leaving 9840112233 WITHOUT CAF so "what next?" detects the missing CAF lead!)
    sqlx::query(
        r#"
        INSERT INTO caf_records (
            case_id, evidence_file_id, source_row_or_page, phone_number,
            subscriber_name, address, operator, circle
        )
        VALUES ($1, $2, 'Page 1', '9876543210', 'Ramesh Kumar', '14 Anna Salai, Chennai', 'Airtel', 'Tamil Nadu')
        "#,
    )
    .bind(case_id)
    .bind(ocr_file_id)
    .execute(pool)
    .await
    .expect("seed caf");

    // Seed Bank Transactions
    let txn1 = Utc.with_ymd_and_hms(2026, 2, 14, 18, 25, 0).unwrap();
    let txn2 = Utc.with_ymd_and_hms(2026, 2, 14, 18, 32, 0).unwrap();
    sqlx::query(
        r#"
        INSERT INTO bank_transactions (
            case_id, evidence_file_id, source_row_or_page, account_number, bank_name,
            txn_date, narration, debit_amount, credit_amount, balance_amount, mode,
            counterparty, reference_number
        )
        VALUES
            ($1, $2, 'Row 4', '309812345678', 'State Bank of India', $3,
             'UPI/DR/404512349988/MULE_ACCT_CHENNAI', 150000.00, NULL, 12000.00, 'UPI',
             'Suresh Traders Mule Acct', 'UTR404512349988'),
            ($1, $2, 'Row 5', '309812345678', 'State Bank of India', $4,
             'IMPS/CR/INCOMING_DEPOSIT', NULL, 150000.00, 162000.00, 'IMPS',
             'Victim Complainant', 'IMPS9988776655')
        "#,
    )
    .bind(case_id)
    .bind(bank_file_id)
    .bind(txn1)
    .bind(txn2)
    .execute(pool)
    .await
    .expect("seed bank txns");

    // Seed OCR extract
    sqlx::query(
        r#"
        INSERT INTO ocr_extracts (
            case_id, evidence_file_id, page_number, extracted_text, confidence_score, label
        )
        VALUES ($1, $2, 1, 'KYC Slip: Subscriber Ramesh Kumar, Mobile 9876543210, Device IMEI 356938035643809', 0.87, 'processed extract (OCR)')
        "#,
    )
    .bind(case_id)
    .bind(ocr_file_id)
    .execute(pool)
    .await
    .expect("seed ocr extract");

    SeededCaseFixture {
        case_id,
        crime_number,
        cdr_file_id,
        cdr_file_name,
        cdr_file_hash,
        bank_file_id,
        bank_file_name,
        bank_file_hash,
        ocr_file_id,
        _temp_dir: temp_dir,
        evidence_dir,
        output_dir,
    }
}

#[tokio::test]
async fn bilingual_mock_llm_answers_en_ta_tanglish_with_verified_citations_and_audit() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "BILING").await;
    let llm = MockLlmProvider::new();
    let actor = ChatActor {
        user_id,
        username: username.clone(),
        role: UserRole::Io,
    };

    // 1. English CDR query
    let en_resp = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Show all calls for 9876543210".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("english chat succeeds");
    assert_eq!(en_resp.language, "en");
    assert!(!en_resp.is_refusal);
    assert!(!en_resp.is_legal_advisory);
    assert!(!en_resp.citations.is_empty());
    assert!(en_resp.content.contains("airtel_cdr_feb2026.csv"));
    assert!(en_resp.content.contains("Row 12"));

    // 2. Tamil case summary & next steps
    let ta_summary = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "வழக்கு சுருக்கம் காட்டு".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("tamil summary succeeds");
    assert_eq!(ta_summary.language, "ta");
    assert!(!ta_summary.is_refusal);
    assert!(!ta_summary.citations.is_empty());
    assert!(ta_summary.content.contains("வழக்கு விசாரணை சுருக்கம்"));

    let ta_next = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "அடுத்து என்ன செய்ய வேண்டும்?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("tamil what-next succeeds");
    assert_eq!(ta_next.language, "ta");
    assert!(!ta_next.is_refusal);
    // Should identify frequent contact 9840112233 missing CAF, bank counterparty, and pending OCR file
    assert!(ta_next.content.contains("9840112233"));
    assert!(ta_next.content.contains("airtel_cdr_feb2026.csv"));
    assert!(ta_next.content.contains("sbi_statement_feb2026.csv"));
    assert!(ta_next.content.contains("tower_dump_pending.pdf"));

    // 3. Mixed Tanglish night calls query
    let tanglish = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Enakku iravu calls kaattu".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("tanglish night calls succeeds");
    assert_eq!(tanglish.language, "ta-en");
    assert!(!tanglish.is_refusal);
    assert!(!tanglish.citations.is_empty());
    assert!(tanglish.content.contains("Row 12"));
    assert!(tanglish.content.contains("indicator") || tanglish.content.contains("Indicator"));

    // 4. Chat-triggered document request in Tamil
    let doc_req = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Airtel-க்கு நோட்டீஸ் தயாரி".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("tamil doc request succeeds");
    assert_eq!(doc_req.language, "ta");
    assert!(doc_req
        .tool_calls
        .iter()
        .any(|t| t.tool_name == "prepare_document_request"));

    // 5. OCR extract query triggers FR-6.5 disclosure
    let ocr_resp = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Show the OCR scanned KYC extract".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .expect("ocr query succeeds");
    assert!(ocr_resp.is_ocr_sourced);
    assert!(ocr_resp.ocr_confidence.unwrap_or(0.0) > 0.8);
    assert!(ocr_resp.content.contains("processed extract (OCR)"));

    // Verify FR-15.9 CHAT_QUERY audit events logged with model_version
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE case_id = $1 AND event_type = 'CHAT_QUERY' AND model_version = 'mock-deterministic:1.0.0'",
    )
    .bind(fx.case_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit_count >= 6);
}

#[tokio::test]
async fn followup_context_resolution_and_strict_cross_case_memory_isolation() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let case_a = seed_rich_case(&pool, user_id, "CASEA").await;

    // Create isolated Case B with NO records for 9876543210
    let temp_b = TempDir::new().unwrap();
    let case_b_id = Uuid::new_v4();
    let out_b = temp_b.path().join("out_b");
    std::fs::create_dir_all(&out_b).unwrap();
    sqlx::query(
        r#"
        INSERT INTO cases (
            id, owner_user_id, crime_number, incident_date, police_station,
            district, description, status, output_folder_path
        )
        VALUES ($1, $2, $3, $4, 'Cyber Crime PS', 'Madurai', 'Separate phishing case', 'OPEN', $5)
        "#,
    )
    .bind(case_b_id)
    .bind(user_id)
    .bind(format!(
        "CR/2026/CASEB/{}",
        &case_b_id.simple().to_string()[..6]
    ))
    .bind(NaiveDate::from_ymd_opt(2026, 2, 20).unwrap())
    .bind(out_b.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let llm = MockLlmProvider::new();
    let actor = ChatActor {
        user_id,
        username,
        role: UserRole::Io,
    };

    // Turn 1 in Case A references 9876543210
    let turn1 = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_a.case_id,
            message: "Show calls for 9876543210".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(!turn1.is_refusal);
    assert!(turn1.content.contains("9876543210"));

    // Turn 2 in Case A: follow-up WITHOUT repeating the number ("and the same number last month?")
    let turn2 = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_a.case_id,
            message: "and the same number last month?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(!turn2.is_refusal);
    assert!(turn2.content.contains("9876543210"));
    assert!(turn2.content.contains("2026-01-19"));
    assert!(turn2.content.contains("Row 28"));
    assert_eq!(turn2.citations.len(), 1);

    // Turn 3 in Case A in Tamil ("அதே எண்ணிற்கு கடந்த மாதம்?")
    let turn3_ta = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_a.case_id,
            message: "அதே எண்ணிற்கு கடந்த மாதம்?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(turn3_ta.language, "ta");
    assert!(!turn3_ta.is_refusal);
    assert!(turn3_ta.content.contains("9876543210"));
    assert!(turn3_ta.content.contains("Row 28"));

    // Trigger FR-11.2 automatic chat_summaries creation with a tight token budget in Case A
    let _ = ChatOrchestrator::send_message_with_options(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_a.case_id,
            message: "Summarize case findings".into(),
            preferred_language: None,
            request_id: None,
        },
        60, // small budget to force automatic summarization
        2,
        None,
    )
    .await
    .unwrap();

    let case_a_summaries = ChatOrchestrator::get_summaries(&pool, case_a.case_id)
        .await
        .unwrap();
    assert!(
        !case_a_summaries.is_empty(),
        "FR-11.2 auto-summarization must create a chat_summaries row for Case A"
    );

    // CRITICAL FR-11.3 ISOLATION CHECK: Ask the exact follow-up inside Case B!
    // Case B MUST NEVER leak 9876543210 or any history/summary from Case A!
    let case_b_resp = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_b_id,
            message: "and the same number last month?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(case_b_resp.is_refusal);
    assert!(case_b_resp.citations.is_empty());
    assert!(
        !case_b_resp.content.contains("9876543210"),
        "Case A phone number leaked into Case B!"
    );

    let case_b_summaries = ChatOrchestrator::get_summaries(&pool, case_b_id)
        .await
        .unwrap();
    assert!(case_b_summaries.is_empty());
}

#[tokio::test]
async fn missing_data_refusal_prevents_fabrication() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "REFUSE").await;
    let llm = MockLlmProvider::new();
    let actor = ChatActor {
        user_id,
        username,
        role: UserRole::Io,
    };

    // Unknown phone number
    let resp_phone = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Show all calls for 9999888877".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(resp_phone.is_refusal);
    assert!(resp_phone.citations.is_empty());
    assert!(!resp_phone.content.contains("9840112233"));

    // Unknown bank / entity in Tamil
    let resp_bank_ta = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Axis Bank கணக்கு 99998888777766 பரிமாற்றங்களைக் காட்டு".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(resp_bank_ta.is_refusal);
    assert!(resp_bank_ta.citations.is_empty());
}

#[tokio::test]
async fn legal_advisory_guardrail_blocks_unprompted_and_includes_disclaimer_when_requested() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "LEGAL").await;
    let llm = MockLlmProvider::new();
    let actor = ChatActor {
        user_id,
        username,
        role: UserRole::Io,
    };

    // 1. Regular CDR query -> ZERO unprompted legal sections (FR-10.1)
    let regular = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "List the CDR calls and bank transactions for this case".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(!regular.is_legal_advisory);
    for forbidden in [
        "IPC", "BNS", "BNSS", "IT Act", "66C", "66D", "BSA", "PMLA", "TRAI",
    ] {
        assert!(
            !regular.content.contains(forbidden),
            "regular query leaked unprompted legal token '{forbidden}': {}",
            regular.content
        );
    }

    // 2. Explicit English legal query -> grounded legal provisions + exact Legal Cell disclaimer (FR-10.2)
    let legal_en = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "What applicable legal sections apply to this case?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert!(legal_en.is_legal_advisory);
    assert!(!legal_en.is_refusal);
    assert!(!legal_en.citations.is_empty());
    assert!(legal_en.content.contains("66C"));
    assert!(legal_en.content.contains("66D"));
    assert!(legal_en.content.contains("318"));
    assert!(legal_en.content.contains("Section 63"));
    assert!(legal_en
        .content
        .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER));

    // 3. Explicit Tamil legal query -> Tamil legal provisions + exact Tamil Legal Cell disclaimer (FR-10.2)
    let legal_ta = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "இந்த வழக்கிற்கு பொருந்தும் சட்டப் பிரிவுகள் என்ன?".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(legal_ta.language, "ta");
    assert!(legal_ta.is_legal_advisory);
    assert!(!legal_ta.is_refusal);
    assert!(legal_ta
        .content
        .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA));
}

#[tokio::test]
async fn ollama_adapter_enforces_loopback_and_streams_from_local_mock_server() {
    // 1. Strict loopback-only rejection
    for external_url in [
        "https://api.openai.com/v1",
        "http://192.168.1.5:11434",
        "http://10.20.30.40:11434",
    ] {
        let res = OllamaLlmProvider::new(OllamaConfig {
            endpoint_url: external_url.into(),
            ..Default::default()
        });
        assert!(res.is_err(), "expected rejection for {external_url}");
        assert_eq!(res.err().unwrap().code, ErrorCode::ValidationError);
    }

    // 2. Local loopback mock HTTP server streaming NDJSON + tool calls + unprompted legal line (which guardrails must strip!)
    let pool = connect_test_db().await;
    let (user_id, _username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "OLLAMA").await;
    let ctx = ChatOrchestrator::load_case_evidence_context(&pool, fx.case_id)
        .await
        .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let captured_request = Arc::new(Mutex::new(String::new()));
    let captured_clone = Arc::clone(&captured_request);

    let server_handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 32768];
        let n = socket.read(&mut buf).await.unwrap();
        *captured_clone.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).to_string();

        let ndjson = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Call detected: 9876543210 -> 9840112233 \",\"tool_calls\":[{\"function\":{\"name\":\"query_cdr\",\"arguments\":{\"phoneNumber\":\"9876543210\"}}}]},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"at night [airtel_cdr_feb2026.csv, Row 12].\\nCharge suspect under IPC Section 420.\"},\"done\":true}\n"
        );
        let http_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            ndjson.len(),
            ndjson
        );
        socket.write_all(http_resp.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
    });

    let provider = OllamaLlmProvider::new(OllamaConfig {
        endpoint_url: format!("http://{addr}"),
        model_name: "bonsai-2:9b".into(),
        num_ctx: 4096,
        stream: true,
        supports_tools: true,
        supports_think_disable: true,
        ..Default::default()
    })
    .unwrap();

    let req = LlmRequest {
        case_id: fx.case_id,
        user_message: "Show night calls for 9876543210".into(),
        preferred_language: None,
        detected_language: SupportedLanguage::En,
        system_prompt: "System prompt".into(),
        history: vec![],
        summaries: vec![],
        evidence_context: ctx,
        available_tools: LlmToolCatalog::all_tools(),
    };

    let chunks = Arc::new(Mutex::new(Vec::<String>::new()));
    let chunks_clone = Arc::clone(&chunks);
    let response = provider
        .generate_stream(
            req,
            Box::new(move |delta| {
                chunks_clone.lock().unwrap().push(delta);
            }),
        )
        .await
        .expect("loopback ollama stream succeeds");

    server_handle.await.unwrap();

    // Verify request payload carried /api/chat and "think":false
    let raw_req = captured_request.lock().unwrap().clone();
    assert!(raw_req.contains("POST /api/chat"));
    assert!(raw_req.contains("\"think\":false"));

    // Verify streaming, tool call, verified citation, AND that guardrail stripped unprompted IPC Section 420!
    assert_eq!(chunks.lock().unwrap().len(), 2);
    assert!(!response.is_refusal);
    assert!(!response.is_legal_advisory);
    assert!(!response.content.contains("IPC Section 420"));
    assert_eq!(response.citations.len(), 1);
    assert_eq!(response.citations[0].file_name, "airtel_cdr_feb2026.csv");
    assert_eq!(response.citations[0].location, "Row 12");
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].tool_name, "query_cdr");
}

#[tokio::test]
async fn template_persistence_missing_fields_check_and_full_rendering() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "TPL").await;

    // 1. Seed & list built-in templates
    let seeded = list_templates(&pool, Some(user_id)).await.unwrap();
    assert!(seeded.len() >= 3);

    // 2. Save a custom reusable template
    let custom = save_template(
        &pool,
        user_id,
        SaveTemplateInput {
            name: format!("Custom Airtel Notice {}", Uuid::new_v4().simple()),
            category: "LETTER".into(),
            target_org: Some("Airtel".into()),
            language: "en".into(),
            template_body: "Notice for Crime {{crime_number}} at {{police_station}} regarding {{target_phone}} from {{date_from}} to {{date_to}} signed by {{officer_name}}."
                .into(),
        },
    )
    .await
    .unwrap();
    assert!(custom.placeholders.contains(&"target_phone".to_string()));
    assert!(custom.placeholders.contains(&"date_from".to_string()));

    let actor = DocumentActor {
        user_id,
        username,
        full_name: "Inspector Karthik Subramanian".into(),
        badge_number: Some("TN-CCW-409".into()),
        role: UserRole::Io,
    };
    let model_info = MockLlmProvider::new().provider_info();

    // 3. Omit mandatory fields -> returns MissingFields (FR-12.3) and creates ZERO files
    let missing_res = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(custom.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "LETTER".into(),
            formats: vec!["DOCX".into()],
            title: "Airtel Notice".into(),
            field_overrides: HashMap::from([("target_phone".into(), "9876543210".into())]),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();

    match missing_res {
        GenerateDocumentResult::MissingFields {
            missing_fields,
            prompt_message,
            prompt_message_ta,
        } => {
            assert_eq!(missing_fields, vec!["date_from", "date_to"]);
            assert!(prompt_message.contains("date_from"));
            assert!(prompt_message_ta.contains("date_to"));
        }
        GenerateDocumentResult::Generated { .. } => {
            panic!("expected MissingFields when date_from and date_to are unfilled");
        }
    }

    // 4. Fill all mandatory fields -> succeeds with ZERO {{...}} remaining
    let ok_res = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(custom.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "LETTER".into(),
            formats: vec!["DOCX".into()],
            title: "Airtel Notice".into(),
            field_overrides: HashMap::from([
                ("target_phone".into(), "9876543210".into()),
                ("date_from".into(), "2026-01-01".into()),
                ("date_to".into(), "2026-02-20".into()),
            ]),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();

    match ok_res {
        GenerateDocumentResult::Generated { documents } => {
            assert_eq!(documents.len(), 1);
            assert!(!documents[0].preview_text.contains("{{"));
            assert!(!documents[0].preview_text.contains("}}"));
            assert!(documents[0].preview_text.contains("9876543210"));
        }
        GenerateDocumentResult::MissingFields { missing_fields, .. } => {
            panic!("unexpected MissingFields: {missing_fields:?}");
        }
    }
}

fn read_docx_document_xml(path: &Path) -> String {
    let file = File::open(path).expect("open docx zip");
    let mut archive = ZipArchive::new(file).expect("valid zip archive");
    // Verify required OOXML parts exist
    assert!(archive.by_name("[Content_Types].xml").is_ok());
    assert!(archive.by_name("_rels/.rels").is_ok());
    let mut doc_xml = archive
        .by_name("word/document.xml")
        .expect("word/document.xml exists");
    let mut xml = String::new();
    doc_xml.read_to_string(&mut xml).expect("read document.xml");
    xml
}

fn read_pdf_extracted_text(path: &Path) -> String {
    let doc = PdfDocument::load(path).expect("valid PDF readable by lopdf");
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    assert!(!pages.is_empty(), "PDF must have at least one page");
    doc.extract_text(&pages).expect("extract text from PDF")
}

fn sha256_file(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read file for sha256");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hex::encode(hasher.finalize())
}

#[tokio::test]
async fn document_generation_enforces_fr4_3_fr4_4_and_fr12_6_across_docx_pdf_txt() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "DOCS").await;

    let templates = list_templates(&pool, Some(user_id)).await.unwrap();
    let report_tpl = templates
        .iter()
        .find(|t| t.category == "REPORT")
        .expect("built-in REPORT template");
    let letter_tpl = templates
        .iter()
        .find(|t| t.category == "LETTER")
        .expect("built-in LETTER template");
    let email_tpl = templates
        .iter()
        .find(|t| t.category == "EMAIL_DRAFT")
        .expect("built-in EMAIL_DRAFT template");

    let actor = DocumentActor {
        user_id,
        username: username.clone(),
        full_name: "Inspector Karthik Subramanian".into(),
        badge_number: Some("TN-CCW-409".into()),
        role: UserRole::Io,
    };
    let model_info = MockLlmProvider::new().provider_info();

    // 1. Generate REPORT in both DOCX and PDF (v1)
    let report_v1 = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(report_tpl.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "REPORT".into(),
            formats: vec!["DOCX".into(), "PDF".into()],
            title: "Investigation Summary Report".into(),
            field_overrides: HashMap::new(),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();

    let report_docs_v1 = match report_v1 {
        GenerateDocumentResult::Generated { documents } => documents,
        GenerateDocumentResult::MissingFields { missing_fields, .. } => {
            panic!("unexpected missing fields for report: {missing_fields:?}")
        }
    };
    assert_eq!(report_docs_v1.len(), 2);

    let report_docx = report_docs_v1.iter().find(|d| d.format == "DOCX").unwrap();
    let report_pdf = report_docs_v1.iter().find(|d| d.format == "PDF").unwrap();
    assert_eq!(report_docx.version, 1);
    assert_eq!(report_pdf.version, 1);
    assert!(report_docx.disclaimer_included);
    assert!(report_pdf.disclaimer_included);
    assert!(report_docx.source_file_hashes.len() >= 2);

    // Output must be strictly inside output_dir and NOT inside evidence_dir (FR-12.6)
    assert!(report_docx.file_path.starts_with(&fx.output_dir));
    assert!(!report_docx.file_path.starts_with(&fx.evidence_dir));
    assert_eq!(
        sha256_file(Path::new(&report_docx.file_path)),
        report_docx.sha256_hash
    );
    assert_eq!(
        sha256_file(Path::new(&report_pdf.file_path)),
        report_pdf.sha256_hash
    );

    // Verify DOCX REPORT contents (FR-4.3 + bilingual UTF-8 Tamil preservation)
    let docx_xml = read_docx_document_xml(Path::new(&report_docx.file_path));
    assert!(docx_xml.contains(&fx.crime_number));
    assert!(docx_xml.contains(&fx.cdr_file_name));
    assert!(docx_xml.contains(&fx.cdr_file_hash));
    assert!(docx_xml.contains(&fx.bank_file_name));
    assert!(docx_xml.contains(&fx.bank_file_hash));
    assert!(docx_xml.contains(&username));
    assert!(docx_xml.contains("UTC"));
    assert!(docx_xml.contains("வழக்கு விசாரணை சுருக்க அறிக்கை"));
    assert!(docx_xml.contains(MANDATORY_REPORT_DISCLAIMER));

    // Verify PDF REPORT contents via lopdf (FR-4.3)
    let pdf_text = read_pdf_extracted_text(Path::new(&report_pdf.file_path));
    assert!(pdf_text.contains(&fx.crime_number));
    assert!(pdf_text.contains(&fx.cdr_file_name));
    assert!(pdf_text.contains(&fx.cdr_file_hash));
    assert!(pdf_text.contains(&fx.bank_file_name));
    assert!(pdf_text.contains(&fx.bank_file_hash));
    assert!(pdf_text.contains(&username));
    assert!(pdf_text.contains("UTC"));
    assert!(pdf_text.contains(MANDATORY_REPORT_DISCLAIMER));

    // 2. Regenerate REPORT -> MUST create v2 without overwriting v1 (FR-4.4)
    let report_v2 = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(report_tpl.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "REPORT".into(),
            formats: vec!["DOCX".into(), "PDF".into()],
            title: "Investigation Summary Report".into(),
            field_overrides: HashMap::from([(
                "evidence_findings".into(),
                "Updated v2 findings after supervisor review.".into(),
            )]),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();
    let report_docs_v2 = match report_v2 {
        GenerateDocumentResult::Generated { documents } => documents,
        _ => panic!("expected v2 generation success"),
    };
    let report_docx_v2 = report_docs_v2.iter().find(|d| d.format == "DOCX").unwrap();
    let report_pdf_v2 = report_docs_v2.iter().find(|d| d.format == "PDF").unwrap();
    assert_eq!(report_docx_v2.version, 2);
    assert_eq!(report_pdf_v2.version, 2);
    assert_ne!(report_docx_v2.file_path, report_docx.file_path);
    assert_ne!(report_docx_v2.sha256_hash, report_docx.sha256_hash);
    assert!(
        Path::new(&report_docx.file_path).exists(),
        "v1 DOCX must still exist"
    );
    assert!(
        Path::new(&report_docx_v2.file_path).exists(),
        "v2 DOCX must exist"
    );
    assert!(
        Path::new(&report_pdf.file_path).exists(),
        "v1 PDF must still exist"
    );
    assert!(
        Path::new(&report_pdf_v2.file_path).exists(),
        "v2 PDF must exist"
    );

    // 3. Generate LETTER (DOCX & PDF): MUST include Case Number, User, Timestamp —
    //    and MUST NOT include source file names, source SHA-256 hashes, or report disclaimer (FR-4.3)!
    let letter_res = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(letter_tpl.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "LETTER".into(),
            formats: vec!["DOCX".into(), "PDF".into()],
            title: "Airtel Sec 94 Notice".into(),
            field_overrides: HashMap::from([
                ("operator_name".into(), "Bharti Airtel Limited".into()),
                ("target_phone".into(), "9840112233".into()),
                ("date_from".into(), "2026-01-01".into()),
                ("date_to".into(), "2026-02-20".into()),
            ]),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();
    let letter_docs = match letter_res {
        GenerateDocumentResult::Generated { documents } => documents,
        GenerateDocumentResult::MissingFields { missing_fields, .. } => {
            panic!("unexpected missing fields in letter: {missing_fields:?}")
        }
    };
    let letter_docx = letter_docs.iter().find(|d| d.format == "DOCX").unwrap();
    let letter_pdf = letter_docs.iter().find(|d| d.format == "PDF").unwrap();
    assert!(!letter_docx.disclaimer_included);
    assert!(!letter_pdf.disclaimer_included);
    assert!(letter_docx.source_file_hashes.is_empty());
    assert!(letter_pdf.source_file_hashes.is_empty());

    let letter_xml = read_docx_document_xml(Path::new(&letter_docx.file_path));
    assert!(letter_xml.contains(&fx.crime_number));
    assert!(letter_xml.contains(&username));
    assert!(letter_xml.contains("UTC"));
    assert!(!letter_xml.contains(&fx.cdr_file_name));
    assert!(!letter_xml.contains(&fx.cdr_file_hash));
    assert!(!letter_xml.contains(MANDATORY_REPORT_DISCLAIMER));

    let letter_pdf_text = read_pdf_extracted_text(Path::new(&letter_pdf.file_path));
    assert!(letter_pdf_text.contains(&fx.crime_number));
    assert!(letter_pdf_text.contains(&username));
    assert!(letter_pdf_text.contains("UTC"));
    assert!(!letter_pdf_text.contains(&fx.cdr_file_name));
    assert!(!letter_pdf_text.contains(&fx.cdr_file_hash));
    assert!(!letter_pdf_text.contains(MANDATORY_REPORT_DISCLAIMER));

    // 4. Generate EMAIL_DRAFT (TXT): MUST include Case Number, User, Timestamp —
    //    and MUST NOT include source file hashes or report disclaimer (FR-4.3, FR-12.5)!
    let email_res = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: Some(email_tpl.id),
            ad_hoc_template_name: None,
            ad_hoc_template_body: None,
            category: "EMAIL_DRAFT".into(),
            formats: vec!["TXT".into()],
            title: "SBI Nodal Freeze Email".into(),
            field_overrides: HashMap::from([
                ("bank_name".into(), "State Bank of India".into()),
                ("nodal_email".into(), "nodal.cyber@sbi.example.in".into()),
                ("account_number".into(), "309812345678".into()),
                ("disputed_amount".into(), "150000.00".into()),
                ("transaction_ref".into(), "UTR404512349988".into()),
            ]),
            source_file_ids: None,
        },
    )
    .await
    .unwrap();
    let email_docs = match email_res {
        GenerateDocumentResult::Generated { documents } => documents,
        GenerateDocumentResult::MissingFields { missing_fields, .. } => {
            panic!("unexpected missing fields in email: {missing_fields:?}")
        }
    };
    assert_eq!(email_docs.len(), 1);
    let email_txt_item = &email_docs[0];
    assert!(!email_txt_item.disclaimer_included);
    assert!(email_txt_item.source_file_hashes.is_empty());

    let email_txt = std::fs::read_to_string(&email_txt_item.file_path).unwrap();
    assert!(email_txt.contains("To: nodal.cyber@sbi.example.in"));
    assert!(email_txt.contains(&fx.crime_number));
    assert!(email_txt.contains(&username));
    assert!(email_txt.contains("UTC"));
    assert!(!email_txt.contains(&fx.cdr_file_name));
    assert!(!email_txt.contains(&fx.cdr_file_hash));
    assert!(!email_txt.contains(MANDATORY_REPORT_DISCLAIMER));

    // Verify all 7 generated versions exist in DB & DOC_GENERATE audit logs carry model_version
    let all_docs = DocumentGenerator::list_for_case(&pool, fx.case_id)
        .await
        .unwrap();
    assert_eq!(all_docs.len(), 7);

    let doc_audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE case_id = $1 AND event_type = 'DOC_GENERATE' AND model_version = 'mock-deterministic:1.0.0'",
    )
    .bind(fx.case_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(doc_audit_count, 7);

    // 5. Guard: refuse writing when output_folder_path is nested inside evidence_folder_path
    let bad_case_id = Uuid::new_v4();
    let bad_out = Path::new(&fx.evidence_dir).join("nested_output");
    sqlx::query(
        r#"
        INSERT INTO cases (
            id, owner_user_id, crime_number, incident_date, police_station,
            district, description, status, evidence_folder_path, output_folder_path
        )
        VALUES ($1, $2, $3, $4, 'Cyber Crime PS', 'Chennai', 'Bad folder test', 'OPEN', $5, $6)
        "#,
    )
    .bind(bad_case_id)
    .bind(user_id)
    .bind(format!(
        "CR/2026/BAD/{}",
        &bad_case_id.simple().to_string()[..6]
    ))
    .bind(NaiveDate::from_ymd_opt(2026, 2, 14).unwrap())
    .bind(&fx.evidence_dir)
    .bind(bad_out.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let violation = DocumentGenerator::generate(
        &pool,
        &actor,
        &model_info,
        GenerateDocumentInput {
            case_id: bad_case_id,
            template_id: None,
            ad_hoc_template_name: Some("Adhoc".into()),
            ad_hoc_template_body: Some("Case {{crime_number}}".into()),
            category: "LETTER".into(),
            formats: vec!["DOCX".into()],
            title: "Violation Test".into(),
            field_overrides: HashMap::new(),
            source_file_ids: None,
        },
    )
    .await;
    assert!(violation.is_err());
    assert_eq!(
        violation.err().unwrap().code,
        ErrorCode::EvidenceReadOnlyViolation
    );

    // Verify helper columns remain unused-warning free
    let _ = (fx.cdr_file_id, fx.bank_file_id, fx.ocr_file_id);
    let _ = sqlx::query("SELECT 1")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get::<i32, _>(0);
}

#[tokio::test]
async fn rbac_blocks_admin_from_chat_and_document_generation() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let fx = seed_rich_case(&pool, user_id, "RBAC").await;
    let llm = MockLlmProvider::new();

    let admin_chat_actor = ChatActor {
        user_id,
        username: username.clone(),
        role: UserRole::Admin,
    };
    let chat_err = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &admin_chat_actor,
        SendChatRequest {
            case_id: fx.case_id,
            message: "Summarize case".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(chat_err.code, ErrorCode::AuthForbiddenRole);

    let admin_doc_actor = DocumentActor {
        user_id,
        username,
        full_name: "Admin User".into(),
        badge_number: None,
        role: UserRole::Admin,
    };
    let doc_err = DocumentGenerator::generate(
        &pool,
        &admin_doc_actor,
        &llm.provider_info(),
        GenerateDocumentInput {
            case_id: fx.case_id,
            template_id: None,
            ad_hoc_template_name: Some("Blocked".into()),
            ad_hoc_template_body: Some("Case {{crime_number}}".into()),
            category: "REPORT".into(),
            formats: vec!["PDF".into()],
            title: "Blocked Admin Report".into(),
            field_overrides: HashMap::new(),
            source_file_ids: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(doc_err.code, ErrorCode::AuthForbiddenRole);
}

#[tokio::test]
async fn cross_case_links_grounded_citation_query() {
    let pool = connect_test_db().await;
    let (user_id, username) = seed_user(&pool).await;
    let case_1 = seed_rich_case(&pool, user_id, "XLINK1").await;
    let case_2 = seed_rich_case(&pool, user_id, "XLINK2").await;

    // Seed shared PHONE indicator across both cases owned by the same IO (FR-2.4)
    sqlx::query(
        r#"
        INSERT INTO case_indicators (
            case_id, owner_user_id, indicator_type, normalized_value,
            evidence_file_id, source_location, record_table, record_id
        )
        VALUES
            ($1, $3, 'PHONE', '9840112233', $4, 'Row 12', 'cdr_records', 1),
            ($2, $3, 'PHONE', '9840112233', $5, 'Row 12', 'cdr_records', 2)
        "#,
    )
    .bind(case_1.case_id)
    .bind(case_2.case_id)
    .bind(user_id)
    .bind(case_1.cdr_file_id)
    .bind(case_2.cdr_file_id)
    .execute(&pool)
    .await
    .unwrap();

    let llm = MockLlmProvider::new();
    let actor = ChatActor {
        user_id,
        username,
        role: UserRole::Io,
    };

    let resp = ChatOrchestrator::send_message(
        &pool,
        &llm,
        &actor,
        SendChatRequest {
            case_id: case_1.case_id,
            message: "Show cross-case links for this case".into(),
            preferred_language: None,
            request_id: None,
        },
    )
    .await
    .unwrap();

    assert!(!resp.is_refusal);
    assert!(resp.content.contains("9840112233"));
    assert!(resp.content.contains(&case_2.crime_number));
    assert!(resp.citations.iter().any(|c| c.is_cross_case));
}
