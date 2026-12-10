//! Central Tauri v2 IPC Command Layer implementing all 38 locked commands from `shared/contracts/ipc.ts`.
//! Exclusively owned by the Lead Orchestrator Agent.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::analysis::{
    build_suspect_profile, detect_case_patterns, find_cross_case_links, inspect_source_record,
    query_bank, query_caf, query_cdr, query_ipdr, BankQueryFilter, CafQueryFilter, CdrQueryFilter,
    IpdrQueryFilter, PagedResult,
};
use crate::audit::{event_types, AuditEventInput, AuditQueryResponse, AuditService};
use crate::auth::{AuthService, Clock, CreateUserInput, SystemClock, TouchActivityResult};
use crate::contracts::{
    AnonymisedExportResult, AuditExportResult, AuditQueryFilter, BankTransactionRecord,
    BatchParseResult, CafRecord, CaseStatus, CaseSummary, CdrRecord, ChatMessageItem,
    CreateCaseInput, CrossCaseMatch, DocumentTemplateItem, EvidenceFileItem, EvidenceRecordType,
    FolderScanResult, GenerateDocumentInput, GenerateDocumentResult, GeneratedDocumentItem,
    IntegrityVerificationItem, IpdrRecord, ModelReleaseInfo, PatternIndicator, SaveTemplateInput,
    SendChatRequest, SessionInfo, SourceInspectionPayload, SuspectNumberProfile, UserAccount,
    UserRole,
};
use crate::db::{list_model_releases, register_model_release, CoreDb, RegisterModelReleaseInput};
use crate::documents::{DocumentActor, DocumentGenerator};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::evidence::{CaseService, EvidenceScanner};
use crate::llm::{
    default_app_models_dir, list_gemini_models, list_ollama_models, pull_ollama_model,
    ChatActor, ChatOrchestrator, LlmConnectionTestResult, LlmProviderKind, LlmRuntimeConfigView,
    LlmService, MockLlmProvider, OllamaProcessManager, OllamaRuntimeStatus, PersistedLlmConfig,
    UpdateLlmConfigInput, DEFAULT_CHAT_TOKEN_BUDGET, DEFAULT_GEMINI_ENDPOINT,
    DEFAULT_KEEP_RECENT_TURNS,
};
use crate::parsers::parse_selected_files;
use crate::templates::{list_templates, save_template};
use crate::updater::{
    check_github_update, download_and_launch_github_update, open_allowlisted_url,
    open_local_document_path, verify_and_launch_offline_installer, AppUpdateCheckResult,
    AppUpdateInstallResult,
};

pub const DEFAULT_DATABASE_URL: &str =
    "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/thadayam_main";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockResponse {
    pub is_locked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStreamChunkEvent {
    pub request_id: String,
    pub case_id: Uuid,
    pub delta: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullModelResponse {
    pub ok: bool,
    pub model: String,
    pub status: String,
}

/// Central Tauri managed state holding the localhost PostgreSQL pool, clock,
/// hot-swappable LLM provider (Local Ollama / opt-in Google AI Studio / Mock),
/// managed Ollama server lifecycle, and runtime output/export directory.
pub struct AppState {
    database_url: String,
    db_cell: OnceCell<CoreDb>,
    clock: Arc<dyn Clock>,
    llm_config: RwLock<PersistedLlmConfig>,
    llm: RwLock<Arc<dyn LlmService>>,
    ollama_manager: Arc<OllamaProcessManager>,
    runtime_dir: PathBuf,
}

impl AppState {
    pub fn from_env(runtime_dir: PathBuf) -> Self {
        let database_url =
            std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
        let cfg = PersistedLlmConfig::load_or_default(&runtime_dir);
        let llm: Arc<dyn LlmService> = cfg
            .build_provider()
            .unwrap_or_else(|_| Arc::new(MockLlmProvider::new()));

        Self {
            database_url,
            db_cell: OnceCell::new(),
            clock: Arc::new(SystemClock),
            llm_config: RwLock::new(cfg),
            llm: RwLock::new(llm),
            ollama_manager: Arc::new(OllamaProcessManager::new()),
            runtime_dir,
        }
    }

    pub fn from_parts(
        db: CoreDb,
        clock: Arc<dyn Clock>,
        llm: Arc<dyn LlmService>,
        runtime_dir: PathBuf,
    ) -> Self {
        let cell = OnceCell::new();
        let _ = cell.set(db);
        let mut cfg = PersistedLlmConfig::default_for_runtime(&runtime_dir);
        cfg.provider = llm.provider_info().provider;
        Self {
            database_url: DEFAULT_DATABASE_URL.to_string(),
            db_cell: cell,
            clock,
            llm_config: RwLock::new(cfg),
            llm: RwLock::new(llm),
            ollama_manager: Arc::new(OllamaProcessManager::new()),
            runtime_dir,
        }
    }

    pub async fn db(&self) -> AppResult<&CoreDb> {
        self.db_cell
            .get_or_try_init(|| async { CoreDb::connect_and_migrate(&self.database_url).await })
            .await
    }

    pub fn clock(&self) -> &dyn Clock {
        self.clock.as_ref()
    }

    pub fn llm(&self) -> Arc<dyn LlmService> {
        self.llm.read().expect("llm lock").clone()
    }

    pub fn current_llm_config(&self) -> PersistedLlmConfig {
        self.llm_config.read().expect("llm config lock").clone()
    }

    /// Quietly warms up local Ollama server on startup when OLLAMA mode & auto-start are enabled.
    pub async fn auto_start_ollama_if_configured(&self) {
        let cfg = self.current_llm_config();
        if cfg.provider != LlmProviderKind::Ollama || !cfg.ollama_auto_start {
            return;
        }
        let default_dir = default_app_models_dir(&self.runtime_dir);
        let _ = self
            .ollama_manager
            .ensure_started(
                &cfg.ollama_endpoint_url,
                Path::new(&cfg.ollama_models_dir),
                &default_dir,
                cfg.ollama_binary_path.as_deref(),
                false,
            )
            .await;
    }

    pub fn outputs_root(&self) -> PathBuf {
        self.runtime_dir.join("outputs")
    }

    pub fn exports_root(&self) -> PathBuf {
        self.runtime_dir.join("exports")
    }

    // ---- Testable service dispatchers matching every Tauri IPC command 1-to-1 ----

    pub async fn exec_auth_login(&self, username: &str, password: &str) -> AppResult<SessionInfo> {
        let db = self.db().await?;
        AuthService::login(db.pool(), username, password, self.clock()).await
    }

    pub async fn exec_auth_logout(&self, session_token: &str) -> AppResult<OkResponse> {
        let db = self.db().await?;
        AuthService::logout(db.pool(), session_token).await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn exec_auth_get_session(&self, session_token: &str) -> AppResult<SessionInfo> {
        let db = self.db().await?;
        AuthService::get_session_state(db.pool(), session_token, self.clock()).await
    }

    pub async fn exec_auth_touch_activity(
        &self,
        session_token: &str,
    ) -> AppResult<TouchActivityResult> {
        let db = self.db().await?;
        AuthService::touch_activity(db.pool(), session_token, self.clock()).await
    }

    pub async fn exec_auth_lock_session(&self, session_token: &str) -> AppResult<LockResponse> {
        let db = self.db().await?;
        AuthService::lock_session(db.pool(), session_token).await?;
        Ok(LockResponse { is_locked: true })
    }

    pub async fn exec_auth_unlock_session(
        &self,
        session_token: &str,
        password: &str,
    ) -> AppResult<SessionInfo> {
        let db = self.db().await?;
        AuthService::unlock_session(db.pool(), session_token, password, self.clock()).await
    }

    pub async fn exec_case_list(&self, session_token: &str) -> AppResult<Vec<CaseSummary>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:list",
            self.clock(),
        )
        .await?;
        CaseService::list_cases(db.pool(), session.user.id).await
    }

    pub async fn exec_case_create(
        &self,
        session_token: &str,
        input: CreateCaseInput,
    ) -> AppResult<CaseSummary> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:create",
            self.clock(),
        )
        .await?;
        CaseService::create_case(db.pool(), session.user.id, input, &self.outputs_root()).await
    }

    pub async fn exec_case_get(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<CaseSummary> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:open",
            self.clock(),
        )
        .await?;
        CaseService::get_case(db.pool(), session.user.id, case_id).await
    }

    pub async fn exec_case_update_status(
        &self,
        session_token: &str,
        case_id: Uuid,
        status: CaseStatus,
    ) -> AppResult<CaseSummary> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:open",
            self.clock(),
        )
        .await?;
        CaseService::update_case_status(db.pool(), session.user.id, case_id, status).await
    }

    pub async fn exec_case_assign_folder(
        &self,
        session_token: &str,
        case_id: Uuid,
        folder_path: &str,
    ) -> AppResult<FolderScanResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:assign_folder",
            self.clock(),
        )
        .await?;
        CaseService::assign_evidence_folder(
            db.pool(),
            session.user.id,
            case_id,
            Path::new(folder_path),
        )
        .await
    }

    pub async fn exec_evidence_scan_folder(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<FolderScanResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "evidence:scan",
            self.clock(),
        )
        .await?;
        EvidenceScanner::scan_case_folder(db.pool(), session.user.id, case_id).await
    }

    pub async fn exec_evidence_list(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<Vec<EvidenceFileItem>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "case:open",
            self.clock(),
        )
        .await?;
        EvidenceScanner::list_evidence_files(db.pool(), session.user.id, case_id).await
    }

    pub async fn exec_evidence_reclassify(
        &self,
        session_token: &str,
        case_id: Uuid,
        evidence_file_id: Uuid,
        record_type: EvidenceRecordType,
    ) -> AppResult<EvidenceFileItem> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "evidence:reclassify",
            self.clock(),
        )
        .await?;
        EvidenceScanner::reclassify_evidence_file(
            db.pool(),
            session.user.id,
            case_id,
            evidence_file_id,
            record_type,
        )
        .await
    }

    pub async fn exec_evidence_verify_integrity(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<Vec<IntegrityVerificationItem>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "evidence:scan",
            self.clock(),
        )
        .await?;
        EvidenceScanner::verify_case_integrity(db.pool(), session.user.id, case_id).await
    }

    pub async fn exec_evidence_parse_selected(
        &self,
        session_token: &str,
        case_id: Uuid,
        evidence_file_ids: Vec<Uuid>,
    ) -> AppResult<BatchParseResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "evidence:parse",
            self.clock(),
        )
        .await?;
        // Verify case ownership before parsing
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        let result =
            parse_selected_files(db.pool(), case_id, session.user.id, &evidence_file_ids).await?;

        let file_refs = result
            .summaries
            .iter()
            .map(|s| s.file_name.as_str())
            .collect::<Vec<_>>()
            .join(", ");

        AuditService::record_event(
            db.pool(),
            AuditEventInput::new(event_types::FILE_PARSE, &session.user.username)
                .with_user(session.user.id, session.user.role)
                .with_case_id(case_id)
                .with_source_file_ref(file_refs)
                .with_details(serde_json::json!({
                    "jobId": result.job_id,
                    "status": result.status,
                    "totalRowsRead": result.total_rows_read,
                    "totalRowsImported": result.total_rows_imported,
                    "totalRowsRejected": result.total_rows_rejected
                })),
        )
        .await?;

        Ok(result)
    }

    pub async fn exec_records_query_cdr(
        &self,
        session_token: &str,
        case_id: Uuid,
        filter: CdrQueryFilter,
    ) -> AppResult<PagedResult<CdrRecord>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        query_cdr(db.pool(), case_id, &filter).await
    }

    pub async fn exec_records_query_ipdr(
        &self,
        session_token: &str,
        case_id: Uuid,
        filter: IpdrQueryFilter,
    ) -> AppResult<PagedResult<IpdrRecord>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        query_ipdr(db.pool(), case_id, &filter).await
    }

    pub async fn exec_records_query_caf(
        &self,
        session_token: &str,
        case_id: Uuid,
        filter: CafQueryFilter,
    ) -> AppResult<PagedResult<CafRecord>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        query_caf(db.pool(), case_id, &filter).await
    }

    pub async fn exec_records_query_bank(
        &self,
        session_token: &str,
        case_id: Uuid,
        filter: BankQueryFilter,
    ) -> AppResult<PagedResult<BankTransactionRecord>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        query_bank(db.pool(), case_id, &filter).await
    }

    pub async fn exec_analysis_suspect_profile(
        &self,
        session_token: &str,
        case_id: Uuid,
        phone_number: &str,
    ) -> AppResult<SuspectNumberProfile> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        let profile =
            build_suspect_profile(db.pool(), case_id, session.user.id, phone_number).await?;
        AuditService::record_event(
            db.pool(),
            AuditEventInput::new(event_types::ANALYSIS_QUERY, &session.user.username)
                .with_user(session.user.id, session.user.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "operation": "suspect_profile",
                    "cdrCount": profile.total_cdr_count,
                    "ipdrCount": profile.total_ipdr_count
                })),
        )
        .await?;
        Ok(profile)
    }

    pub async fn exec_analysis_detect_patterns(
        &self,
        session_token: &str,
        case_id: Uuid,
        call_bank_window_minutes: Option<i64>,
    ) -> AppResult<Vec<PatternIndicator>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        let indicators = detect_case_patterns(db.pool(), case_id, call_bank_window_minutes).await?;
        AuditService::record_event(
            db.pool(),
            AuditEventInput::new(event_types::ANALYSIS_QUERY, &session.user.username)
                .with_user(session.user.id, session.user.role)
                .with_case_id(case_id)
                .with_details(serde_json::json!({
                    "operation": "detect_patterns",
                    "indicatorCount": indicators.len()
                })),
        )
        .await?;
        Ok(indicators)
    }

    pub async fn exec_analysis_cross_case_links(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<Vec<CrossCaseMatch>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "analysis:run",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        find_cross_case_links(db.pool(), session.user.id, case_id).await
    }

    pub async fn exec_evidence_inspect_source(
        &self,
        session_token: &str,
        case_id: Uuid,
        record_table: &str,
        record_id: i64,
    ) -> AppResult<SourceInspectionPayload> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "evidence:inspect_source",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        inspect_source_record(db.pool(), case_id, record_table, record_id).await
    }

    pub async fn exec_chat_get_history(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<Vec<ChatMessageItem>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "chat:history",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        ChatOrchestrator::get_history(db.pool(), case_id).await
    }

    pub async fn exec_chat_send_message(
        &self,
        session_token: &str,
        input: SendChatRequest,
        on_chunk: Option<Box<dyn Fn(String) + Send + Sync>>,
    ) -> AppResult<ChatMessageItem> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "chat:send",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, input.case_id).await?;
        let cfg = self.current_llm_config();
        if cfg.provider == LlmProviderKind::Ollama && cfg.ollama_auto_start {
            let default_dir = default_app_models_dir(&self.runtime_dir);
            let _ = self
                .ollama_manager
                .ensure_started(
                    &cfg.ollama_endpoint_url,
                    Path::new(&cfg.ollama_models_dir),
                    &default_dir,
                    cfg.ollama_binary_path.as_deref(),
                    false,
                )
                .await;
        }
        let llm_provider = self.llm();
        let actor = ChatActor {
            user_id: session.user.id,
            username: session.user.username.clone(),
            role: session.user.role,
        };
        ChatOrchestrator::send_message_with_options(
            db.pool(),
            llm_provider.as_ref(),
            &actor,
            input,
            DEFAULT_CHAT_TOKEN_BUDGET,
            DEFAULT_KEEP_RECENT_TURNS,
            on_chunk,
        )
        .await
    }

    pub async fn exec_doc_list_templates(
        &self,
        session_token: &str,
    ) -> AppResult<Vec<DocumentTemplateItem>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "document:list",
            self.clock(),
        )
        .await?;
        list_templates(db.pool(), Some(session.user.id)).await
    }

    pub async fn exec_doc_save_template(
        &self,
        session_token: &str,
        input: SaveTemplateInput,
    ) -> AppResult<DocumentTemplateItem> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "document:template_save",
            self.clock(),
        )
        .await?;
        save_template(db.pool(), session.user.id, input).await
    }

    pub async fn exec_doc_generate(
        &self,
        session_token: &str,
        input: GenerateDocumentInput,
    ) -> AppResult<GenerateDocumentResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "document:generate",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, input.case_id).await?;
        let actor = DocumentActor {
            user_id: session.user.id,
            username: session.user.username.clone(),
            full_name: session.user.full_name.clone(),
            badge_number: session.user.badge_number.clone(),
            role: session.user.role,
        };
        let model_info = self.llm().provider_info();
        DocumentGenerator::generate(db.pool(), &actor, &model_info, input).await
    }

    pub async fn exec_doc_list_generated(
        &self,
        session_token: &str,
        case_id: Uuid,
    ) -> AppResult<Vec<GeneratedDocumentItem>> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Io,
            "document:list",
            self.clock(),
        )
        .await?;
        let _ = CaseService::get_case(db.pool(), session.user.id, case_id).await?;
        DocumentGenerator::list_for_case(db.pool(), case_id).await
    }

    pub async fn exec_admin_list_users(&self, session_token: &str) -> AppResult<Vec<UserAccount>> {
        let db = self.db().await?;
        AuthService::list_users(db.pool(), session_token, self.clock()).await
    }

    pub async fn exec_admin_create_user(
        &self,
        session_token: &str,
        input: CreateUserInput,
    ) -> AppResult<UserAccount> {
        let db = self.db().await?;
        AuthService::create_user(db.pool(), session_token, input, self.clock()).await
    }

    pub async fn exec_admin_update_user_status(
        &self,
        session_token: &str,
        user_id: Uuid,
        is_active: bool,
        inactivity_timeout_mins: Option<i32>,
    ) -> AppResult<UserAccount> {
        let db = self.db().await?;
        AuthService::update_user_status(
            db.pool(),
            session_token,
            user_id,
            is_active,
            inactivity_timeout_mins,
            self.clock(),
        )
        .await
    }

    pub async fn exec_admin_query_audit_logs(
        &self,
        session_token: &str,
        filter: AuditQueryFilter,
    ) -> AppResult<AuditQueryResponse> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Admin,
            "admin:audit_view",
            self.clock(),
        )
        .await?;
        AuditService::query_audit_logs_for_actor(db.pool(), &filter, &session.user).await
    }

    pub async fn exec_admin_export_audit_logs(
        &self,
        session_token: &str,
        filter: AuditQueryFilter,
        format: &str,
    ) -> AppResult<AuditExportResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Admin,
            "admin:audit_export",
            self.clock(),
        )
        .await?;
        AuditService::export_audit_logs(
            db.pool(),
            &filter,
            format,
            &self.exports_root().join("audit"),
            &session.user,
        )
        .await
    }

    pub async fn exec_admin_export_anonymised_data(
        &self,
        session_token: &str,
        case_ids: Option<Vec<Uuid>>,
    ) -> AppResult<AnonymisedExportResult> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Admin,
            "admin:anonymised_export",
            self.clock(),
        )
        .await?;
        AuditService::export_anonymised_cases(
            db.pool(),
            case_ids.as_deref(),
            &self.exports_root().join("anonymised"),
            &session.user,
        )
        .await
    }

    pub async fn exec_admin_list_models(
        &self,
        session_token: &str,
    ) -> AppResult<Vec<ModelReleaseInfo>> {
        let db = self.db().await?;
        let _ = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;
        list_model_releases(db.pool()).await
    }

    pub async fn exec_admin_register_model(
        &self,
        session_token: &str,
        input: RegisterModelReleaseInput,
    ) -> AppResult<ModelReleaseInfo> {
        let db = self.db().await?;
        let session = AuthService::require_role(
            db.pool(),
            session_token,
            UserRole::Admin,
            "admin:model_update",
            self.clock(),
        )
        .await?;
        register_model_release(db.pool(), input, &session.user).await
    }

    pub async fn exec_llm_get_config(
        &self,
        session_token: &str,
    ) -> AppResult<LlmRuntimeConfigView> {
        let db = self.db().await?;
        let _ = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;
        Ok(self.current_llm_config().to_view(&self.runtime_dir))
    }

    pub async fn exec_llm_update_config(
        &self,
        session_token: &str,
        input: UpdateLlmConfigInput,
    ) -> AppResult<LlmRuntimeConfigView> {
        let db = self.db().await?;
        let session = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;

        let mut next_cfg = self.current_llm_config();
        let prev_dir = next_cfg.ollama_models_dir.clone();
        next_cfg.apply_update(input)?;
        let next_provider = next_cfg.build_provider()?;
        next_cfg.save(&self.runtime_dir)?;

        {
            let mut cfg_guard = self.llm_config.write().expect("llm config lock");
            *cfg_guard = next_cfg.clone();
        }
        {
            let mut llm_guard = self.llm.write().expect("llm lock");
            *llm_guard = next_provider;
        }

        // If user switched to OLLAMA (or changed models dir), start/restart managed Ollama cleanly
        if next_cfg.provider == LlmProviderKind::Ollama && next_cfg.ollama_auto_start {
            let dir_changed = prev_dir != next_cfg.ollama_models_dir;
            let default_dir = default_app_models_dir(&self.runtime_dir);
            let _ = self
                .ollama_manager
                .ensure_started(
                    &next_cfg.ollama_endpoint_url,
                    Path::new(&next_cfg.ollama_models_dir),
                    &default_dir,
                    next_cfg.ollama_binary_path.as_deref(),
                    dir_changed,
                )
                .await;
        }

        let active_tag = next_cfg.active_model_label();
        let _ = AuditService::record_event(
            db.pool(),
            AuditEventInput::new(event_types::MODEL_UPDATE, &session.user.username)
                .with_user(session.user.id, session.user.role)
                .with_model_version(&active_tag)
                .with_details(serde_json::json!({
                    "provider": next_cfg.provider.as_db_str(),
                    "ollamaModel": next_cfg.ollama_model,
                    "ollamaModelsDir": next_cfg.ollama_models_dir,
                    "geminiModel": next_cfg.gemini_model,
                    "geminiCloudOptIn": next_cfg.gemini_cloud_opt_in,
                    "isOfflineMode": next_cfg.provider != LlmProviderKind::Gemini
                })),
        )
        .await;

        Ok(next_cfg.to_view(&self.runtime_dir))
    }

    pub async fn exec_llm_ollama_status(
        &self,
        session_token: &str,
    ) -> AppResult<OllamaRuntimeStatus> {
        let db = self.db().await?;
        let _ = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;
        let cfg = self.current_llm_config();
        let default_dir = default_app_models_dir(&self.runtime_dir);
        Ok(self
            .ollama_manager
            .status(
                &cfg.ollama_endpoint_url,
                Path::new(&cfg.ollama_models_dir),
                &default_dir,
                cfg.ollama_binary_path.as_deref(),
            )
            .await)
    }

    pub async fn exec_llm_ollama_start(
        &self,
        session_token: &str,
        models_dir: Option<String>,
        binary_path: Option<String>,
        restart: bool,
    ) -> AppResult<OllamaRuntimeStatus> {
        let db = self.db().await?;
        let _ = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;
        let mut cfg = self.current_llm_config();
        let mut changed = false;
        if let Some(dir) = models_dir {
            let trimmed = dir.trim();
            if !trimmed.is_empty() && trimmed != cfg.ollama_models_dir {
                cfg.ollama_models_dir = trimmed.to_string();
                changed = true;
            }
        }
        if let Some(bin) = binary_path {
            let trimmed = bin.trim();
            let next_bin = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
            if next_bin != cfg.ollama_binary_path {
                cfg.ollama_binary_path = next_bin;
                changed = true;
            }
        }
        if changed {
            let _ = cfg.save(&self.runtime_dir);
            let mut guard = self.llm_config.write().expect("llm config lock");
            *guard = cfg.clone();
        }
        let default_dir = default_app_models_dir(&self.runtime_dir);
        self.ollama_manager
            .ensure_started(
                &cfg.ollama_endpoint_url,
                Path::new(&cfg.ollama_models_dir),
                &default_dir,
                cfg.ollama_binary_path.as_deref(),
                restart || changed,
            )
            .await
    }

    pub async fn exec_llm_test_connection(
        &self,
        session_token: &str,
        provider_override: Option<LlmProviderKind>,
        ollama_endpoint_override: Option<String>,
        ollama_model_override: Option<String>,
        gemini_api_key_override: Option<String>,
        gemini_model_override: Option<String>,
    ) -> AppResult<LlmConnectionTestResult> {
        let db = self.db().await?;
        let _ = AuthService::validate_session(db.pool(), session_token, self.clock()).await?;
        let cfg = self.current_llm_config();
        let target_provider = provider_override.unwrap_or(cfg.provider);
        let started = Instant::now();

        match target_provider {
            LlmProviderKind::Mock => Ok(LlmConnectionTestResult {
                ok: true,
                provider: LlmProviderKind::Mock,
                message: "Deterministic local mock provider ready (offline).".to_string(),
                latency_ms: started.elapsed().as_millis() as u64,
                available_models: vec!["mock-deterministic".to_string()],
            }),
            LlmProviderKind::Ollama => {
                let endpoint = ollama_endpoint_override
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| cfg.ollama_endpoint_url.clone());
                let target_model = ollama_model_override
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| cfg.ollama_model.clone());
                match list_ollama_models(&endpoint).await {
                    Ok(models) => {
                        let names: Vec<String> = models.into_iter().map(|m| m.name).collect();
                        let has_target = names.iter().any(|n| n == &target_model);
                        let msg = if names.is_empty() {
                            format!(
                                "Connected to Ollama at {endpoint}, but 0 models found in {}. Download a model below.",
                                cfg.ollama_models_dir
                            )
                        } else if has_target {
                            format!(
                                "Connected to local Ollama ({endpoint}). Model '{target_model}' is ready ({} installed).",
                                names.len()
                            )
                        } else {
                            format!(
                                "Connected to local Ollama ({endpoint}) with {} model(s), but '{target_model}' is not pulled yet.",
                                names.len()
                            )
                        };
                        Ok(LlmConnectionTestResult {
                            ok: true,
                            provider: LlmProviderKind::Ollama,
                            message: msg,
                            latency_ms: started.elapsed().as_millis() as u64,
                            available_models: names,
                        })
                    }
                    Err(err) => Ok(LlmConnectionTestResult {
                        ok: false,
                        provider: LlmProviderKind::Ollama,
                        message: err.message,
                        latency_ms: started.elapsed().as_millis() as u64,
                        available_models: vec![],
                    }),
                }
            }
            LlmProviderKind::Gemini => {
                let key = gemini_api_key_override
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| cfg.gemini_api_key.clone())
                    .unwrap_or_default();
                let target_model = gemini_model_override
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| cfg.gemini_model.clone());
                match list_gemini_models(DEFAULT_GEMINI_ENDPOINT, &key).await {
                    Ok((models, ms)) => Ok(LlmConnectionTestResult {
                        ok: true,
                        provider: LlmProviderKind::Gemini,
                        message: format!(
                            "Google AI Studio key verified ({} Gemini models available; selected '{target_model}').",
                            models.len()
                        ),
                        latency_ms: ms,
                        available_models: models,
                    }),
                    Err(err) => Ok(LlmConnectionTestResult {
                        ok: false,
                        provider: LlmProviderKind::Gemini,
                        message: err.message,
                        latency_ms: started.elapsed().as_millis() as u64,
                        available_models: vec![],
                    }),
                }
            }
        }
    }
}

fn parse_uuid(raw: &str, field: &str) -> AppResult<Uuid> {
    Uuid::parse_str(raw.trim()).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationError,
            format!("Invalid UUID for field '{field}'."),
        )
        .with_field(field)
    })
}

// ============================================================================
// Tauri v2 IPC Commands (all 38 locked commands from shared/contracts/ipc.ts)
// ============================================================================

#[tauri::command]
pub async fn auth_login(
    state: State<'_, AppState>,
    username: String,
    password: String,
) -> AppResult<SessionInfo> {
    state.exec_auth_login(&username, &password).await
}

#[tauri::command]
pub async fn auth_logout(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<OkResponse> {
    state.exec_auth_logout(&session_token).await
}

#[tauri::command]
pub async fn auth_get_session(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<SessionInfo> {
    state.exec_auth_get_session(&session_token).await
}

#[tauri::command]
pub async fn auth_touch_activity(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<TouchActivityResult> {
    state.exec_auth_touch_activity(&session_token).await
}

#[tauri::command]
pub async fn auth_lock_session(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<LockResponse> {
    state.exec_auth_lock_session(&session_token).await
}

#[tauri::command]
pub async fn auth_unlock_session(
    state: State<'_, AppState>,
    session_token: String,
    password: String,
) -> AppResult<SessionInfo> {
    state
        .exec_auth_unlock_session(&session_token, &password)
        .await
}

#[tauri::command]
pub async fn case_list(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<Vec<CaseSummary>> {
    state.exec_case_list(&session_token).await
}

#[tauri::command]
pub async fn case_create(
    state: State<'_, AppState>,
    session_token: String,
    input: CreateCaseInput,
) -> AppResult<CaseSummary> {
    state.exec_case_create(&session_token, input).await
}

#[tauri::command]
pub async fn case_get(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<CaseSummary> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state.exec_case_get(&session_token, cid).await
}

#[tauri::command]
pub async fn case_update_status(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    status: CaseStatus,
) -> AppResult<CaseSummary> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_case_update_status(&session_token, cid, status)
        .await
}

#[tauri::command]
pub async fn case_assign_folder(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    folder_path: String,
) -> AppResult<FolderScanResult> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_case_assign_folder(&session_token, cid, &folder_path)
        .await
}

#[tauri::command]
pub async fn evidence_scan_folder(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<FolderScanResult> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state.exec_evidence_scan_folder(&session_token, cid).await
}

#[tauri::command]
pub async fn evidence_list(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<Vec<EvidenceFileItem>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state.exec_evidence_list(&session_token, cid).await
}

#[tauri::command]
pub async fn evidence_reclassify(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    evidence_file_id: String,
    record_type: EvidenceRecordType,
) -> AppResult<EvidenceFileItem> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let fid = parse_uuid(&evidence_file_id, "evidenceFileId")?;
    state
        .exec_evidence_reclassify(&session_token, cid, fid, record_type)
        .await
}

#[tauri::command]
pub async fn evidence_verify_integrity(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<Vec<IntegrityVerificationItem>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_evidence_verify_integrity(&session_token, cid)
        .await
}

#[tauri::command]
pub async fn evidence_parse_selected(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    evidence_file_ids: Vec<String>,
) -> AppResult<BatchParseResult> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let mut fids = Vec::with_capacity(evidence_file_ids.len());
    for raw in &evidence_file_ids {
        fids.push(parse_uuid(raw, "evidenceFileIds")?);
    }
    state
        .exec_evidence_parse_selected(&session_token, cid, fids)
        .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn records_query_cdr(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    phone_filter: Option<String>,
    call_type: Option<String>,
    night_only: Option<bool>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> AppResult<PagedResult<CdrRecord>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let filter = CdrQueryFilter {
        phone_filter,
        call_type,
        night_only,
        limit,
        offset,
        ..Default::default()
    };
    state
        .exec_records_query_cdr(&session_token, cid, filter)
        .await
}

#[tauri::command]
pub async fn records_query_ipdr(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    ip_filter: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> AppResult<PagedResult<IpdrRecord>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let filter = IpdrQueryFilter {
        ip_filter,
        limit,
        offset,
        ..Default::default()
    };
    state
        .exec_records_query_ipdr(&session_token, cid, filter)
        .await
}

#[tauri::command]
pub async fn records_query_caf(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    query: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> AppResult<PagedResult<CafRecord>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let filter = CafQueryFilter {
        query,
        limit,
        offset,
    };
    state
        .exec_records_query_caf(&session_token, cid, filter)
        .await
}

#[tauri::command]
pub async fn records_query_bank(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    query: Option<String>,
    mode: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> AppResult<PagedResult<BankTransactionRecord>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    let filter = BankQueryFilter {
        query,
        mode,
        limit,
        offset,
        ..Default::default()
    };
    state
        .exec_records_query_bank(&session_token, cid, filter)
        .await
}

#[tauri::command]
pub async fn analysis_suspect_profile(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    phone_number: String,
) -> AppResult<SuspectNumberProfile> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_analysis_suspect_profile(&session_token, cid, &phone_number)
        .await
}

#[tauri::command]
pub async fn analysis_detect_patterns(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    call_bank_window_minutes: Option<i64>,
) -> AppResult<Vec<PatternIndicator>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_analysis_detect_patterns(&session_token, cid, call_bank_window_minutes)
        .await
}

#[tauri::command]
pub async fn analysis_cross_case_links(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<Vec<CrossCaseMatch>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_analysis_cross_case_links(&session_token, cid)
        .await
}

#[tauri::command]
pub async fn evidence_inspect_source(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
    record_table: String,
    record_id: i64,
) -> AppResult<SourceInspectionPayload> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state
        .exec_evidence_inspect_source(&session_token, cid, &record_table, record_id)
        .await
}

#[tauri::command]
pub async fn chat_get_history(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<Vec<ChatMessageItem>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state.exec_chat_get_history(&session_token, cid).await
}

#[tauri::command]
pub async fn chat_send_message(
    app: AppHandle,
    state: State<'_, AppState>,
    session_token: String,
    input: SendChatRequest,
) -> AppResult<ChatMessageItem> {
    let req_id = input
        .request_id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let cid = input.case_id;
    let app_clone = app.clone();
    let req_id_clone = req_id.clone();

    let on_chunk: Box<dyn Fn(String) + Send + Sync> = Box::new(move |delta: String| {
        let _ = app_clone.emit(
            "chat:stream-chunk",
            ChatStreamChunkEvent {
                request_id: req_id_clone.clone(),
                case_id: cid,
                delta,
                done: false,
            },
        );
    });

    let msg = state
        .exec_chat_send_message(&session_token, input, Some(on_chunk))
        .await?;

    let _ = app.emit(
        "chat:stream-chunk",
        ChatStreamChunkEvent {
            request_id: req_id,
            case_id: cid,
            delta: String::new(),
            done: true,
        },
    );

    Ok(msg)
}

#[tauri::command]
pub async fn doc_list_templates(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<Vec<DocumentTemplateItem>> {
    state.exec_doc_list_templates(&session_token).await
}

#[tauri::command]
pub async fn doc_save_template(
    state: State<'_, AppState>,
    session_token: String,
    input: SaveTemplateInput,
) -> AppResult<DocumentTemplateItem> {
    state.exec_doc_save_template(&session_token, input).await
}

#[tauri::command]
pub async fn doc_generate(
    state: State<'_, AppState>,
    session_token: String,
    input: GenerateDocumentInput,
) -> AppResult<GenerateDocumentResult> {
    state.exec_doc_generate(&session_token, input).await
}

#[tauri::command]
pub async fn doc_list_generated(
    state: State<'_, AppState>,
    session_token: String,
    case_id: String,
) -> AppResult<Vec<GeneratedDocumentItem>> {
    let cid = parse_uuid(&case_id, "caseId")?;
    state.exec_doc_list_generated(&session_token, cid).await
}

#[tauri::command]
pub async fn admin_list_users(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<Vec<UserAccount>> {
    state.exec_admin_list_users(&session_token).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn admin_create_user(
    state: State<'_, AppState>,
    session_token: String,
    username: String,
    full_name: String,
    badge_number: Option<String>,
    role: UserRole,
    password: String,
    inactivity_timeout_mins: Option<i32>,
) -> AppResult<UserAccount> {
    state
        .exec_admin_create_user(
            &session_token,
            CreateUserInput {
                username,
                full_name,
                badge_number,
                role,
                password,
                inactivity_timeout_mins,
            },
        )
        .await
}

#[tauri::command]
pub async fn admin_update_user_status(
    state: State<'_, AppState>,
    session_token: String,
    user_id: String,
    is_active: bool,
    inactivity_timeout_mins: Option<i32>,
) -> AppResult<UserAccount> {
    let uid = parse_uuid(&user_id, "userId")?;
    state
        .exec_admin_update_user_status(&session_token, uid, is_active, inactivity_timeout_mins)
        .await
}

#[tauri::command]
pub async fn admin_query_audit_logs(
    state: State<'_, AppState>,
    session_token: String,
    filter: AuditQueryFilter,
) -> AppResult<AuditQueryResponse> {
    state
        .exec_admin_query_audit_logs(&session_token, filter)
        .await
}

#[tauri::command]
pub async fn admin_export_audit_logs(
    state: State<'_, AppState>,
    session_token: String,
    filter: AuditQueryFilter,
    format: String,
) -> AppResult<AuditExportResult> {
    state
        .exec_admin_export_audit_logs(&session_token, filter, &format)
        .await
}

#[tauri::command]
pub async fn admin_export_anonymised_data(
    state: State<'_, AppState>,
    session_token: String,
    case_ids: Option<Vec<String>>,
) -> AppResult<AnonymisedExportResult> {
    let parsed_ids = match case_ids {
        Some(list) => {
            let mut out = Vec::with_capacity(list.len());
            for raw in &list {
                out.push(parse_uuid(raw, "caseIds")?);
            }
            Some(out)
        }
        None => None,
    };
    state
        .exec_admin_export_anonymised_data(&session_token, parsed_ids)
        .await
}

#[tauri::command]
pub async fn admin_list_models(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<Vec<ModelReleaseInfo>> {
    state.exec_admin_list_models(&session_token).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn admin_register_model(
    state: State<'_, AppState>,
    session_token: String,
    model_name: String,
    version: String,
    provider: String,
    license: String,
    sha256_hash: String,
    activate: bool,
) -> AppResult<ModelReleaseInfo> {
    state
        .exec_admin_register_model(
            &session_token,
            RegisterModelReleaseInput {
                model_name,
                version,
                provider,
                license,
                sha256_hash,
                endpoint_url: None,
                num_ctx: None,
                supports_tools: None,
                supports_think_disable: None,
                activate,
            },
        )
        .await
}

#[tauri::command]
pub async fn llm_get_config(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<LlmRuntimeConfigView> {
    state.exec_llm_get_config(&session_token).await
}

#[tauri::command]
pub async fn llm_update_config(
    state: State<'_, AppState>,
    session_token: String,
    input: UpdateLlmConfigInput,
) -> AppResult<LlmRuntimeConfigView> {
    state.exec_llm_update_config(&session_token, input).await
}

#[tauri::command]
pub async fn llm_ollama_status(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<OllamaRuntimeStatus> {
    state.exec_llm_ollama_status(&session_token).await
}

#[tauri::command]
pub async fn llm_ollama_start(
    state: State<'_, AppState>,
    session_token: String,
    models_dir: Option<String>,
    binary_path: Option<String>,
    restart: Option<bool>,
) -> AppResult<OllamaRuntimeStatus> {
    state
        .exec_llm_ollama_start(&session_token, models_dir, binary_path, restart.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn llm_ollama_pull(
    app: AppHandle,
    state: State<'_, AppState>,
    session_token: String,
    model: String,
) -> AppResult<PullModelResponse> {
    let db = state.db().await?;
    let session = AuthService::validate_session(db.pool(), &session_token, state.clock()).await?;
    let cfg = state.current_llm_config();

    // Ensure local Ollama server is running before initiating pull
    let default_dir = default_app_models_dir(&state.runtime_dir);
    let status = state
        .ollama_manager
        .ensure_started(
            &cfg.ollama_endpoint_url,
            Path::new(&cfg.ollama_models_dir),
            &default_dir,
            cfg.ollama_binary_path.as_deref(),
            false,
        )
        .await?;
    if !status.server_running {
        return Err(AppError::new(
            ErrorCode::LlmProviderError,
            "Local Ollama server could not be started. Verify Ollama is installed and try again.",
        ));
    }

    let final_status = pull_ollama_model(&cfg.ollama_endpoint_url, &model, |ev| {
        let _ = app.emit("llm_pull_progress", ev);
    })
    .await?;

    let _ = AuditService::record_event(
        db.pool(),
        AuditEventInput::new(event_types::MODEL_UPDATE, &session.user.username)
            .with_user(session.user.id, session.user.role)
            .with_model_version(&model)
            .with_details(serde_json::json!({
                "action": "ollama_pull",
                "model": model,
                "modelsDir": cfg.ollama_models_dir,
                "status": final_status
            })),
    )
    .await;

    Ok(PullModelResponse {
        ok: true,
        model,
        status: final_status,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn llm_test_connection(
    state: State<'_, AppState>,
    session_token: String,
    provider: Option<LlmProviderKind>,
    ollama_endpoint_url: Option<String>,
    ollama_model: Option<String>,
    gemini_api_key: Option<String>,
    gemini_model: Option<String>,
) -> AppResult<LlmConnectionTestResult> {
    state
        .exec_llm_test_connection(
            &session_token,
            provider,
            ollama_endpoint_url,
            ollama_model,
            gemini_api_key,
            gemini_model,
        )
        .await
}

#[tauri::command]
pub async fn app_check_update(
    state: State<'_, AppState>,
    session_token: String,
) -> AppResult<AppUpdateCheckResult> {
    let db = state.db().await?;
    let _ = AuthService::validate_session(db.pool(), &session_token, state.clock()).await?;
    check_github_update().await
}

#[tauri::command]
pub async fn app_download_and_install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    session_token: String,
    download_url: String,
    asset_name: String,
    checksum_url: Option<String>,
) -> AppResult<AppUpdateInstallResult> {
    let db = state.db().await?;
    let session = AuthService::validate_session(db.pool(), &session_token, state.clock()).await?;

    let result = download_and_launch_github_update(
        &download_url,
        &asset_name,
        checksum_url.as_deref(),
        &state.runtime_dir,
        |ev| {
            let _ = app.emit("app_update_progress", ev);
        },
    )
    .await?;

    let _ = AuditService::record_event(
        db.pool(),
        AuditEventInput::new(event_types::MODEL_UPDATE, &session.user.username)
            .with_user(session.user.id, session.user.role)
            .with_details(serde_json::json!({
                "action": "app_github_update",
                "assetName": asset_name,
                "sha256Hash": result.sha256_hash,
                "checksumVerified": result.checksum_verified
            })),
    )
    .await;

    Ok(result)
}

#[tauri::command]
pub async fn app_install_offline_update(
    state: State<'_, AppState>,
    session_token: String,
    installer_path: String,
    expected_sha256: Option<String>,
) -> AppResult<AppUpdateInstallResult> {
    let db = state.db().await?;
    let session = AuthService::validate_session(db.pool(), &session_token, state.clock()).await?;

    let result = verify_and_launch_offline_installer(
        Path::new(&installer_path),
        expected_sha256.as_deref(),
    )?;

    let _ = AuditService::record_event(
        db.pool(),
        AuditEventInput::new(event_types::MODEL_UPDATE, &session.user.username)
            .with_user(session.user.id, session.user.role)
            .with_details(serde_json::json!({
                "action": "app_offline_update",
                "installerPath": result.installer_path,
                "sha256Hash": result.sha256_hash,
                "checksumVerified": result.checksum_verified
            })),
    )
    .await;

    Ok(result)
}

#[tauri::command]
pub async fn app_open_external_url(url: String) -> AppResult<OkResponse> {
    open_allowlisted_url(&url)?;
    Ok(OkResponse { ok: true })
}

#[tauri::command]
pub async fn app_open_local_path(
    state: State<'_, AppState>,
    session_token: String,
    path: String,
    reveal_in_folder: Option<bool>,
) -> AppResult<OkResponse> {
    let db = state.db().await?;
    let _ = AuthService::validate_session(db.pool(), &session_token, state.clock()).await?;
    open_local_document_path(&path, reveal_in_folder.unwrap_or(false))?;
    Ok(OkResponse { ok: true })
}
