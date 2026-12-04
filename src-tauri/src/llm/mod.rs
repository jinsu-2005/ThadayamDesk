//! Module owned by Agent 4 (LLM Adapter & Documents — feat/llm-adapter-docs).
//! Provides modular local LLM abstraction (`LlmService`), bilingual detection,
//! FR-15.5 system prompts, deterministic guardrails, loopback-only Ollama adapter,
//! deterministic Mock provider, and case-isolated PostgreSQL chat orchestration.

pub mod chat_orchestrator;
pub mod guardrails;
pub mod language;
pub mod mock_provider;
pub mod ollama;
pub mod prompts;
pub mod service;

pub use chat_orchestrator::{
    append_audit_event, estimate_tokens, ChatActor, ChatOrchestrator, ChatSummaryRecord,
    DEFAULT_CHAT_TOKEN_BUDGET, DEFAULT_KEEP_RECENT_TURNS,
};
pub use guardrails::{is_legal_advice_requested, validate_and_enforce_guardrails};
pub use language::{detect_language, SupportedLanguage};
pub use mock_provider::{MockLlmProvider, MOCK_MODEL_NAME, MOCK_MODEL_VERSION};
pub use ollama::{
    validate_loopback_url, OllamaConfig, OllamaLlmProvider, DEFAULT_OLLAMA_ENDPOINT,
    DEFAULT_OLLAMA_MODEL,
};
pub use prompts::{build_evidence_context_block, build_system_prompt};
pub use service::{
    CaseContextMetadata, CaseEvidenceContext, ConversationTurn, LlmProviderKind,
    LlmProviderMetadata, LlmRequest, LlmResponse, LlmService, LlmToolCatalog, LlmToolDefinition,
    OcrExtractSnapshot, ALLOWED_LLM_TOOLS,
};
