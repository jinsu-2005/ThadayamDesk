//! Persistent runtime LLM configuration stored strictly inside `<runtime_dir>/llm-config.json`.
//! Keeps API keys out of git and audit logs while supporting instant hot-swapping between
//! Local Ollama (`D:\OLLAMA\models` or app-default folder), optional Google AI Studio (Gemini),
//! and deterministic Mock mode.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::gemini::{
    validate_gemini_endpoint, GeminiConfig, GeminiLlmProvider, DEFAULT_GEMINI_ENDPOINT,
    DEFAULT_GEMINI_MODEL,
};
use crate::llm::mock_provider::{MockLlmProvider, MOCK_MODEL_NAME, MOCK_MODEL_VERSION};
use crate::llm::ollama::{
    validate_loopback_url, OllamaConfig, OllamaLlmProvider, DEFAULT_OLLAMA_ENDPOINT,
};
use crate::llm::ollama_manager::{
    default_app_models_dir, detect_ollama_binary, resolve_initial_models_dir,
};
use crate::llm::service::{LlmProviderKind, LlmService};

pub const DEFAULT_LOCAL_OLLAMA_MODEL: &str = "qwen3.5:4b";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedLlmConfig {
    pub provider: LlmProviderKind,
    pub ollama_endpoint_url: String,
    pub ollama_model: String,
    pub ollama_models_dir: String,
    pub ollama_binary_path: Option<String>,
    pub ollama_auto_start: bool,
    pub ollama_num_ctx: i32,
    pub ollama_disable_thinking: bool,
    pub gemini_endpoint_url: String,
    pub gemini_model: String,
    pub gemini_cloud_opt_in: bool,
    pub gemini_api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmRuntimeConfigView {
    pub provider: LlmProviderKind,
    pub ollama_endpoint_url: String,
    pub ollama_model: String,
    pub ollama_models_dir: String,
    pub default_ollama_models_dir: String,
    pub ollama_binary_path: Option<String>,
    pub ollama_auto_start: bool,
    pub ollama_num_ctx: i32,
    pub ollama_disable_thinking: bool,
    pub gemini_model: String,
    pub gemini_cloud_opt_in: bool,
    pub gemini_api_key_configured: bool,
    pub gemini_api_key_hint: Option<String>,
    pub active_model_label: String,
    pub is_offline_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLlmConfigInput {
    pub provider: LlmProviderKind,
    pub ollama_endpoint_url: Option<String>,
    pub ollama_model: Option<String>,
    pub ollama_models_dir: Option<String>,
    pub ollama_binary_path: Option<String>,
    pub ollama_auto_start: Option<bool>,
    pub ollama_num_ctx: Option<i32>,
    pub ollama_disable_thinking: Option<bool>,
    pub gemini_model: Option<String>,
    pub gemini_cloud_opt_in: Option<bool>,
    pub gemini_api_key: Option<String>,
    pub clear_gemini_api_key: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmConnectionTestResult {
    pub ok: bool,
    pub provider: LlmProviderKind,
    pub message: String,
    pub latency_ms: u64,
    pub available_models: Vec<String>,
}

pub fn config_file_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("llm-config.json")
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.len() <= 8 {
        return "••••••••".to_string();
    }
    format!("{}••••{}", &trimmed[..4], &trimmed[trimmed.len() - 4..])
}

impl PersistedLlmConfig {
    pub fn default_for_runtime(runtime_dir: &Path) -> Self {
        let initial_models_dir = resolve_initial_models_dir(runtime_dir);
        let detected_bin = detect_ollama_binary(None).map(|p| p.display().to_string());

        let env_provider = std::env::var("THADAYAM_LLM_PROVIDER")
            .ok()
            .and_then(|s| LlmProviderKind::from_str_loose(&s));

        let env_model = std::env::var("THADAYAM_OLLAMA_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let env_gemini_key = std::env::var("GEMINI_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        // Prefer OLLAMA when binary exists unless caller explicitly requested MOCK
        let provider = env_provider.unwrap_or_else(|| {
            if detected_bin.is_some() {
                LlmProviderKind::Ollama
            } else {
                LlmProviderKind::Mock
            }
        });

        Self {
            provider,
            ollama_endpoint_url: std::env::var("THADAYAM_OLLAMA_URL")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_OLLAMA_ENDPOINT.to_string()),
            ollama_model: env_model.unwrap_or_else(|| DEFAULT_LOCAL_OLLAMA_MODEL.to_string()),
            ollama_models_dir: initial_models_dir.display().to_string(),
            ollama_binary_path: detected_bin,
            ollama_auto_start: true,
            ollama_num_ctx: 8192,
            ollama_disable_thinking: true,
            gemini_endpoint_url: DEFAULT_GEMINI_ENDPOINT.to_string(),
            gemini_model: DEFAULT_GEMINI_MODEL.to_string(),
            gemini_cloud_opt_in: false,
            gemini_api_key: env_gemini_key,
        }
    }

    pub fn load_or_default(runtime_dir: &Path) -> Self {
        let path = config_file_path(runtime_dir);
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = serde_json::from_str::<PersistedLlmConfig>(&raw) {
                if parsed.ollama_models_dir.trim().is_empty() {
                    parsed.ollama_models_dir = resolve_initial_models_dir(runtime_dir)
                        .display()
                        .to_string();
                }
                if parsed.ollama_binary_path.is_none() {
                    parsed.ollama_binary_path =
                        detect_ollama_binary(None).map(|p| p.display().to_string());
                }
                // Respect explicit THADAYAM_LLM_PROVIDER=mock for automated test harnesses
                if let Ok(env_p) = std::env::var("THADAYAM_LLM_PROVIDER") {
                    if env_p.eq_ignore_ascii_case("mock") {
                        parsed.provider = LlmProviderKind::Mock;
                    }
                }
                return parsed;
            }
        }
        Self::default_for_runtime(runtime_dir)
    }

    pub fn save(&self, runtime_dir: &Path) -> AppResult<()> {
        fs::create_dir_all(runtime_dir)?;
        let path = config_file_path(runtime_dir);
        let json = serde_json::to_string_pretty(self).map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed serializing LLM config: {e}"),
            )
        })?;
        fs::write(path, json)?;
        Ok(())
    }

    pub fn apply_update(&mut self, input: UpdateLlmConfigInput) -> AppResult<()> {
        if let Some(url) = input.ollama_endpoint_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                validate_loopback_url(trimmed)?;
                self.ollama_endpoint_url = trimmed.to_string();
            }
        }
        if let Some(model) = input.ollama_model {
            let trimmed = model.trim();
            if !trimmed.is_empty() {
                self.ollama_model = trimmed.to_string();
            }
        }
        if let Some(dir) = input.ollama_models_dir {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                self.ollama_models_dir = trimmed.to_string();
            }
        }
        if let Some(bin) = input.ollama_binary_path {
            let trimmed = bin.trim();
            self.ollama_binary_path = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if let Some(auto_start) = input.ollama_auto_start {
            self.ollama_auto_start = auto_start;
        }
        if let Some(num_ctx) = input.ollama_num_ctx {
            self.ollama_num_ctx = num_ctx.clamp(4096, 32768);
        }
        if let Some(disable_think) = input.ollama_disable_thinking {
            self.ollama_disable_thinking = disable_think;
        }
        if let Some(g_model) = input.gemini_model {
            let trimmed = g_model.trim();
            if !trimmed.is_empty() {
                self.gemini_model = trimmed.to_string();
            }
        }
        if let Some(opt_in) = input.gemini_cloud_opt_in {
            self.gemini_cloud_opt_in = opt_in;
        }
        if input.clear_gemini_api_key == Some(true) {
            self.gemini_api_key = None;
        } else if let Some(key) = input.gemini_api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                self.gemini_api_key = Some(trimmed.to_string());
            }
        }

        // Validate chosen provider constraints cleanly
        match input.provider {
            LlmProviderKind::Ollama => {
                validate_loopback_url(&self.ollama_endpoint_url)?;
            }
            LlmProviderKind::Gemini => {
                validate_gemini_endpoint(&self.gemini_endpoint_url)?;
                if !self.gemini_cloud_opt_in {
                    return Err(AppError::validation(
                        "geminiCloudOptIn",
                        "Please confirm the Cloud API opt-in notice before activating Google AI Studio.",
                    )
                    .with_ta("Google AI Studio-வை இயக்குவதற்கு முன் கிளவுட் API உறுதிப்படுத்தலைத் தேர்ந்தெடுக்கவும்."));
                }
                if self
                    .gemini_api_key
                    .as_deref()
                    .map(|k| k.trim().is_empty())
                    .unwrap_or(true)
                {
                    return Err(AppError::validation(
                        "geminiApiKey",
                        "Please enter a Google AI Studio API key before activating Gemini mode.",
                    )
                    .with_ta("Gemini முறையை இயக்குவதற்கு முன் Google AI Studio API விசையை உள்ளிடவும்."));
                }
            }
            LlmProviderKind::Mock => {}
        }

        self.provider = input.provider;
        Ok(())
    }

    pub fn active_model_label(&self) -> String {
        match self.provider {
            LlmProviderKind::Ollama => format!("{} (local)", self.ollama_model),
            LlmProviderKind::Gemini => format!("{} (cloud)", self.gemini_model),
            LlmProviderKind::Mock => format!("{MOCK_MODEL_NAME} {MOCK_MODEL_VERSION}"),
        }
    }

    pub fn to_view(&self, runtime_dir: &Path) -> LlmRuntimeConfigView {
        let configured = self
            .gemini_api_key
            .as_deref()
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false);
        LlmRuntimeConfigView {
            provider: self.provider,
            ollama_endpoint_url: self.ollama_endpoint_url.clone(),
            ollama_model: self.ollama_model.clone(),
            ollama_models_dir: self.ollama_models_dir.clone(),
            default_ollama_models_dir: default_app_models_dir(runtime_dir).display().to_string(),
            ollama_binary_path: self.ollama_binary_path.clone(),
            ollama_auto_start: self.ollama_auto_start,
            ollama_num_ctx: self.ollama_num_ctx,
            ollama_disable_thinking: self.ollama_disable_thinking,
            gemini_model: self.gemini_model.clone(),
            gemini_cloud_opt_in: self.gemini_cloud_opt_in,
            gemini_api_key_configured: configured,
            gemini_api_key_hint: self.gemini_api_key.as_deref().map(mask_api_key),
            active_model_label: self.active_model_label(),
            is_offline_mode: self.provider != LlmProviderKind::Gemini,
        }
    }

    /// Instantiates the live `LlmService` matching this configuration.
    pub fn build_provider(&self) -> AppResult<Arc<dyn LlmService>> {
        match self.provider {
            LlmProviderKind::Mock => Ok(Arc::new(MockLlmProvider::new())),
            LlmProviderKind::Ollama => {
                let version_tag = self
                    .ollama_model
                    .split_once(':')
                    .map(|(_, tag)| tag.to_string())
                    .unwrap_or_else(|| "local".to_string());
                let provider = OllamaLlmProvider::new(OllamaConfig {
                    endpoint_url: self.ollama_endpoint_url.clone(),
                    model_name: self.ollama_model.clone(),
                    model_version: version_tag,
                    license: "Local Ollama Open-Weights".to_string(),
                    sha256_hash: "0".repeat(64),
                    num_ctx: self.ollama_num_ctx,
                    stream: true,
                    // Full grounded CaseEvidenceContext is supplied in system prompt for reliable 1-pass answers
                    supports_tools: false,
                    supports_think_disable: self.ollama_disable_thinking,
                    timeout_secs: 180,
                })?;
                Ok(Arc::new(provider))
            }
            LlmProviderKind::Gemini => {
                let api_key = self.gemini_api_key.clone().unwrap_or_default();
                let provider = GeminiLlmProvider::new(GeminiConfig {
                    endpoint_url: self.gemini_endpoint_url.clone(),
                    model_name: self.gemini_model.clone(),
                    api_key,
                    timeout_secs: 90,
                })?;
                Ok(Arc::new(provider))
            }
        }
    }
}
