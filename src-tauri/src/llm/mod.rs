//! Modular LLM abstraction (`LlmService`), bilingual detection, FR-15.5 system prompts,
//! deterministic guardrails, loopback-only Ollama adapter + local server/pull manager,
//! optional opt-in Google AI Studio (Gemini) adapter, deterministic Mock provider,
//! runtime configuration persistence, and case-isolated PostgreSQL chat orchestration.

pub mod chat_orchestrator;
pub mod citations;
pub mod gemini;
pub mod guardrails;
pub mod language;
pub mod mock_provider;
pub mod ollama;
pub mod ollama_manager;
pub mod prompts;
pub mod runtime_config;
pub mod service;

pub use chat_orchestrator::{
    append_audit_event, estimate_tokens, ChatActor, ChatOrchestrator, ChatSummaryRecord,
    DEFAULT_CHAT_TOKEN_BUDGET, DEFAULT_KEEP_RECENT_TURNS,
};
pub use gemini::{
    list_gemini_models, validate_gemini_endpoint, GeminiConfig, GeminiLlmProvider,
    DEFAULT_GEMINI_ENDPOINT, DEFAULT_GEMINI_MODEL,
};
pub use guardrails::{is_legal_advice_requested, validate_and_enforce_guardrails};
pub use language::{detect_language, SupportedLanguage};
pub use mock_provider::{MockLlmProvider, MOCK_MODEL_NAME, MOCK_MODEL_VERSION};
pub use ollama::{
    validate_loopback_url, OllamaConfig, OllamaLlmProvider, DEFAULT_OLLAMA_ENDPOINT,
    DEFAULT_OLLAMA_MODEL,
};
pub use ollama_manager::{
    default_app_models_dir, detect_ollama_binary, list_ollama_models, pull_ollama_model,
    resolve_initial_models_dir, LlmPullProgressEvent, OllamaModelInfo, OllamaProcessManager,
    OllamaRuntimeStatus,
};
pub use prompts::{build_evidence_context_block, build_system_prompt};
pub use runtime_config::{
    LlmConnectionTestResult, LlmRuntimeConfigView, PersistedLlmConfig, UpdateLlmConfigInput,
    DEFAULT_LOCAL_OLLAMA_MODEL,
};
pub use service::{
    CaseContextMetadata, CaseEvidenceContext, ConversationTurn, LlmProviderKind,
    LlmProviderMetadata, LlmRequest, LlmResponse, LlmService, LlmToolCatalog, LlmToolDefinition,
    OcrExtractSnapshot, ALLOWED_LLM_TOOLS,
};
