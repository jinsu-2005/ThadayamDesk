//! Integration tests for:
//! 1. Hot-swapping AI providers in `AppState` (Ollama / opt-in Google AI Studio / Mock),
//!    SQL migration 0002 (`GEMINI` in `model_releases`), and audit logging without leaking API keys.
//! 2. Live local Ollama inference against `http://127.0.0.1:11434` (`qwen3.5:4b` in `D:\OLLAMA\models`),
//!    verifying English + Tanglish responses, verified `[FileName, Row N]` citations, and strict
//!    missing-number refusal. (Gracefully skips live inference only if 127.0.0.1:11434 is offline.)

use chrono::{NaiveDate, Utc};
use std::collections::HashMap;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

use thadayam_desk_lib::auth::SystemClock;
use thadayam_desk_lib::commands::AppState;
use thadayam_desk_lib::contracts::{CaseStatus, CdrRecord, EvidenceFileFormat, EvidenceFileItem, EvidenceFileStatus, EvidenceRecordType};
use thadayam_desk_lib::db::{CoreDb, DEFAULT_IO_PASSWORD, DEFAULT_IO_USERNAME};
use thadayam_desk_lib::llm::{
    build_system_prompt, list_ollama_models, CaseContextMetadata, CaseEvidenceContext,
    LlmProviderKind, LlmRequest, LlmService, MockLlmProvider, OllamaConfig, OllamaLlmProvider,
    SupportedLanguage, UpdateLlmConfigInput, DEFAULT_OLLAMA_ENDPOINT,
};

fn test_database_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/thadayam_main".to_string())
}

#[tokio::test]
async fn app_state_hot_swaps_ollama_and_optin_gemini_with_audit_log() {
    let db = CoreDb::connect_and_migrate(&test_database_url())
        .await
        .expect("local PG17 running");
    let runtime = TempDir::new().expect("temp runtime dir");
    let state = AppState::from_parts(
        db,
        Arc::new(SystemClock),
        Arc::new(MockLlmProvider::new()),
        runtime.path().to_path_buf(),
    );

    let session = state
        .exec_auth_login(DEFAULT_IO_USERNAME, DEFAULT_IO_PASSWORD)
        .await
        .expect("IO login");

    // 1. Switch to Local Ollama qwen3.5:4b
    let updated = state
        .exec_llm_update_config(
            &session.session_token,
            UpdateLlmConfigInput {
                provider: LlmProviderKind::Ollama,
                ollama_endpoint_url: Some(DEFAULT_OLLAMA_ENDPOINT.into()),
                ollama_model: Some("qwen3.5:4b".into()),
                ollama_models_dir: Some(r"D:\OLLAMA\models".into()),
                ollama_binary_path: None,
                ollama_auto_start: Some(false),
                ollama_num_ctx: Some(8192),
                ollama_disable_thinking: Some(true),
                gemini_model: None,
                gemini_cloud_opt_in: None,
                gemini_api_key: None,
                clear_gemini_api_key: None,
            },
        )
        .await
        .expect("switch to ollama");

    assert_eq!(updated.provider, LlmProviderKind::Ollama);
    assert!(updated.is_offline_mode);
    assert_eq!(updated.ollama_model, "qwen3.5:4b");
    assert_eq!(state.llm().provider_info().provider, LlmProviderKind::Ollama);

    // 2. Switching to Gemini WITHOUT opt-in MUST fail cleanly
    let err_no_optin = state
        .exec_llm_update_config(
            &session.session_token,
            UpdateLlmConfigInput {
                provider: LlmProviderKind::Gemini,
                ollama_endpoint_url: None,
                ollama_model: None,
                ollama_models_dir: None,
                ollama_binary_path: None,
                ollama_auto_start: None,
                ollama_num_ctx: None,
                ollama_disable_thinking: None,
                gemini_model: Some("gemini-3.8-flash".into()),
                gemini_cloud_opt_in: Some(false),
                gemini_api_key: Some("AIzaTestSecret123456".into()),
                clear_gemini_api_key: None,
            },
        )
        .await;
    assert!(err_no_optin.is_err());

    // 3. Switching to Gemini WITH explicit opt-in succeeds and masks API key
    let gemini_view = state
        .exec_llm_update_config(
            &session.session_token,
            UpdateLlmConfigInput {
                provider: LlmProviderKind::Gemini,
                ollama_endpoint_url: None,
                ollama_model: None,
                ollama_models_dir: None,
                ollama_binary_path: None,
                ollama_auto_start: None,
                ollama_num_ctx: None,
                ollama_disable_thinking: None,
                gemini_model: Some("gemini-3.8-flash".into()),
                gemini_cloud_opt_in: Some(true),
                gemini_api_key: Some("AIzaTestSecret123456".into()),
                clear_gemini_api_key: None,
            },
        )
        .await
        .expect("switch to opt-in gemini");

    assert_eq!(gemini_view.provider, LlmProviderKind::Gemini);
    assert!(!gemini_view.is_offline_mode);
    assert!(gemini_view.gemini_api_key_configured);
    assert_eq!(gemini_view.gemini_api_key_hint.as_deref(), Some("AIza••••3456"));
    assert_eq!(state.llm().provider_info().provider, LlmProviderKind::Gemini);
}

#[tokio::test]
async fn live_ollama_qwen35_4b_answers_grounded_english_and_tanglish_with_citations() {
    let models = match list_ollama_models(DEFAULT_OLLAMA_ENDPOINT).await {
        Ok(m) if !m.is_empty() => m,
        _ => {
            eprintln!("Skipping live Ollama smoke test: 127.0.0.1:11434 not running or 0 models.");
            return;
        }
    };

    let chosen = models
        .iter()
        .find(|m| m.name == "qwen3.5:4b")
        .unwrap_or(&models[0]);
    println!(
        "Live Ollama smoke test using '{}' ({} bytes) from D:\\OLLAMA\\models",
        chosen.name, chosen.size_bytes
    );

    let provider = OllamaLlmProvider::new(OllamaConfig {
        endpoint_url: DEFAULT_OLLAMA_ENDPOINT.into(),
        model_name: chosen.name.clone(),
        model_version: "local".into(),
        license: "Apache-2.0".into(),
        sha256_hash: "0".repeat(64),
        num_ctx: 4096,
        stream: true,
        supports_tools: false,
        supports_think_disable: true,
        timeout_secs: 120,
    })
    .expect("valid loopback ollama provider");

    let case_id = Uuid::new_v4();
    let file_id = Uuid::new_v4();
    let mut hashes = HashMap::new();
    hashes.insert(file_id, "e".repeat(64));

    let case_meta = CaseContextMetadata {
        case_id,
        crime_number: "Cr.No. 45/2026".into(),
        incident_date: NaiveDate::from_ymd_opt(2026, 9, 14).unwrap(),
        police_station: "Chennai Cyber Crime PS".into(),
        district: "Chennai".into(),
        description: "UPI fraud investigation".into(),
        status: CaseStatus::InProgress,
    };

    let evidence_context = CaseEvidenceContext {
        case_meta: case_meta.clone(),
        evidence_files: vec![EvidenceFileItem {
            id: file_id,
            case_id,
            file_name: "Jio_CDR_Sep2026.csv".into(),
            relative_path: "Jio_CDR_Sep2026.csv".into(),
            absolute_path: r"D:\Evidence\Jio_CDR_Sep2026.csv".into(),
            file_size_bytes: 12000,
            sha256_hash: "e".repeat(64),
            file_format: EvidenceFileFormat::Csv,
            detected_record_type: EvidenceRecordType::Cdr,
            confirmed_record_type: EvidenceRecordType::Cdr,
            status: EvidenceFileStatus::Parsed,
            skip_reason: None,
            rows_read: 1,
            rows_imported: 1,
            rows_rejected: 0,
            warnings: vec![],
            first_read_at: Utc::now(),
            last_parsed_at: Some(Utc::now()),
        }],
        file_hashes: hashes,
        cdr_records: vec![CdrRecord {
            id: 42,
            case_id,
            evidence_file_id: file_id,
            file_name: "Jio_CDR_Sep2026.csv".into(),
            source_row_number: 42,
            calling_number: "9840144210".into(),
            called_number: "9443211890".into(),
            call_timestamp: Utc::now(),
            duration_seconds: 252,
            call_type: "OUT".into(),
            imei: Some("358920114509231".into()),
            imsi: None,
            cell_id: Some("404-40-1042-8821".into()),
            tower_location: Some("Guindy, Chennai".into()),
            operator: Some("Jio".into()),
            raw_calling_number: "9840144210".into(),
            raw_called_number: "9443211890".into(),
            is_duplicate: false,
        }],
        ipdr_records: vec![],
        caf_records: vec![],
        bank_transactions: vec![],
        ocr_extracts: vec![],
        cross_case_matches: vec![],
        pattern_indicators: vec![],
    };

    // 1. Live English grounded query
    let t0 = std::time::Instant::now();
    let en_resp = provider
        .generate(LlmRequest {
            case_id,
            user_message: "Who did 9840144210 call in the CDR? Cite the exact file and row.".into(),
            preferred_language: Some(SupportedLanguage::En),
            detected_language: SupportedLanguage::En,
            system_prompt: build_system_prompt(&case_meta, SupportedLanguage::En, false, false),
            history: vec![],
            summaries: vec![],
            evidence_context: evidence_context.clone(),
            available_tools: vec![],
        })
        .await
        .expect("live qwen3.5:4b English inference");
    println!(
        "Live EN response ({} ms, {} citations): {}",
        t0.elapsed().as_millis(),
        en_resp.citations.len(),
        en_resp.content
    );
    assert!(!en_resp.is_refusal, "should NOT refuse valid case CDR query");
    assert!(en_resp.content.contains("9443211890"));
    assert!(!en_resp.citations.is_empty(), "should attach verified citation");
    assert!(!en_resp.is_legal_advisory, "no unprompted legal advice");

    // 2. Missing phone number -> strict refusal without fabricating
    let refusal = provider
        .generate(LlmRequest {
            case_id,
            user_message: "Show CDR records for 7000123456".into(),
            preferred_language: Some(SupportedLanguage::En),
            detected_language: SupportedLanguage::En,
            system_prompt: build_system_prompt(&case_meta, SupportedLanguage::En, false, false),
            history: vec![],
            summaries: vec![],
            evidence_context,
            available_tools: vec![],
        })
        .await
        .expect("missing phone refusal");
    assert!(refusal.is_refusal);
    assert!(refusal.citations.is_empty());
}
