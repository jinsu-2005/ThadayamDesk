//! Local Ollama runtime lifecycle manager, model-directory resolver,
//! live `/api/tags` discovery, and streaming `/api/pull` model downloader.
//!
//! Supports BOTH:
//! - Existing Ollama installations / custom folders (e.g., `D:\OLLAMA\models`), and
//! - Fresh installations defaulting to `<app_runtime_dir>\ollama-models`.

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::ollama::validate_loopback_url;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelInfo {
    pub name: String,
    pub size_bytes: u64,
    pub digest: String,
    pub modified_at: String,
    pub parameter_size: Option<String>,
    pub quantization_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaRuntimeStatus {
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub server_running: bool,
    pub managed_by_app: bool,
    pub endpoint_url: String,
    pub models_dir: String,
    pub default_models_dir: String,
    pub installed_models: Vec<OllamaModelInfo>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmPullProgressEvent {
    pub model: String,
    pub status: String,
    pub completed_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub done: bool,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagEntry>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagEntry {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: String,
    #[serde(default)]
    modified_at: String,
    #[serde(default)]
    details: Option<OllamaTagDetails>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagDetails {
    #[serde(default)]
    parameter_size: Option<String>,
    #[serde(default)]
    quantization_level: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaPullChunk {
    #[serde(default)]
    status: String,
    #[serde(default)]
    completed: Option<u64>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

/// Default app-local models directory for fresh installs: `<runtime_dir>/ollama-models`.
pub fn default_app_models_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("ollama-models")
}

/// Resolves initial Ollama models directory:
/// 1. Existing `OLLAMA_MODELS` environment variable if set and non-empty
/// 2. Existing `D:\OLLAMA\models` folder on Windows if present
/// 3. Fallback to `<runtime_dir>/ollama-models` (app-contained default for new users)
pub fn resolve_initial_models_dir(runtime_dir: &Path) -> PathBuf {
    if let Ok(env_dir) = std::env::var("OLLAMA_MODELS") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let existing_d = PathBuf::from(r"D:\OLLAMA\models");
        if existing_d.exists() {
            return existing_d;
        }
    }
    default_app_models_dir(runtime_dir)
}

/// Detects an existing `ollama` executable from explicit path, standard install locations, or `PATH`.
pub fn detect_ollama_binary(preferred: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = preferred {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("Ollama")
                    .join("ollama.exe"),
            );
        }
        candidates.push(PathBuf::from(r"C:\Program Files\Ollama\ollama.exe"));
        candidates.push(PathBuf::from(r"D:\OLLAMA\ollama.exe"));
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for c in ["/usr/local/bin/ollama", "/usr/bin/ollama"] {
            let p = PathBuf::from(c);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    // Fallback: search PATH
    let bin_name = if cfg!(target_os = "windows") {
        "ollama.exe"
    } else {
        "ollama"
    };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Fetches installed models from a loopback Ollama server (`GET /api/tags`).
pub async fn list_ollama_models(endpoint_url: &str) -> AppResult<Vec<OllamaModelInfo>> {
    let mut url = validate_loopback_url(endpoint_url)?;
    url.set_path("/api/tags");

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Failed building local Ollama HTTP client: {e}"),
            )
        })?;

    let resp = client.get(url).send().await.map_err(|e| {
        AppError::new(
            ErrorCode::LlmProviderError,
            format!("Local Ollama server at {endpoint_url} is not reachable: {e}"),
        )
    })?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::new(
            ErrorCode::LlmProviderError,
            format!("Ollama /api/tags returned HTTP {status}: {body}"),
        ));
    }

    let parsed: OllamaTagsResponse = resp.json().await.map_err(|e| {
        AppError::new(
            ErrorCode::LlmProviderError,
            format!("Failed parsing Ollama /api/tags response: {e}"),
        )
    })?;

    Ok(parsed
        .models
        .into_iter()
        .map(|m| OllamaModelInfo {
            name: m.name,
            size_bytes: m.size,
            digest: m.digest,
            modified_at: m.modified_at,
            parameter_size: m.details.as_ref().and_then(|d| d.parameter_size.clone()),
            quantization_level: m
                .details
                .as_ref()
                .and_then(|d| d.quantization_level.clone()),
        })
        .collect())
}

/// Streams a model pull (`POST /api/pull`) through the local Ollama server, saving weights
/// into whichever `OLLAMA_MODELS` directory the local Ollama server is configured with.
pub async fn pull_ollama_model<F>(
    endpoint_url: &str,
    model_name: &str,
    mut on_progress: F,
) -> AppResult<String>
where
    F: FnMut(LlmPullProgressEvent),
{
    let trimmed_model = model_name.trim();
    if trimmed_model.is_empty() {
        return Err(AppError::validation(
            "model",
            "Model name (e.g. qwen3.5:4b) is required.",
        ));
    }

    let mut url = validate_loopback_url(endpoint_url)?;
    url.set_path("/api/pull");

    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Failed building Ollama pull client: {e}"),
            )
        })?;

    let resp = client
        .post(url)
        .json(&json!({ "name": trimmed_model, "stream": true }))
        .send()
        .await
        .map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!(
                    "Cannot reach local Ollama server at {endpoint_url} to pull '{trimmed_model}': {e}"
                ),
            )
        })?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::new(
            ErrorCode::LlmProviderError,
            format!("Ollama pull failed with HTTP {status}: {body}"),
        ));
    }

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    let mut last_status = "starting".to_string();

    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res.map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Stream interrupted while pulling '{trimmed_model}': {e}"),
            )
        })?;
        buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(nl) = buf.find('\n') {
            let line = buf[..nl].trim().to_string();
            buf.drain(..=nl);
            if line.is_empty() {
                continue;
            }
            let parsed: OllamaPullChunk = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if let Some(err) = parsed.error {
                on_progress(LlmPullProgressEvent {
                    model: trimmed_model.to_string(),
                    status: "error".into(),
                    completed_bytes: 0,
                    total_bytes: 0,
                    percent: 0,
                    done: true,
                    error: Some(err.clone()),
                });
                return Err(AppError::new(
                    ErrorCode::LlmProviderError,
                    format!("Ollama pull error for '{trimmed_model}': {err}"),
                ));
            }
            let completed = parsed.completed.unwrap_or(0);
            let total = parsed.total.unwrap_or(0);
            let percent = if total > 0 {
                ((completed.saturating_mul(100)) / total).min(100) as u8
            } else if parsed.status.eq_ignore_ascii_case("success") {
                100
            } else {
                0
            };
            let is_done = parsed.status.eq_ignore_ascii_case("success");
            last_status = parsed.status.clone();
            on_progress(LlmPullProgressEvent {
                model: trimmed_model.to_string(),
                status: parsed.status,
                completed_bytes: completed,
                total_bytes: total,
                percent,
                done: is_done,
                error: None,
            });
        }
    }

    on_progress(LlmPullProgressEvent {
        model: trimmed_model.to_string(),
        status: "success".into(),
        completed_bytes: 0,
        total_bytes: 0,
        percent: 100,
        done: true,
        error: None,
    });

    Ok(last_status)
}

/// Manages an optional app-spawned `ollama serve` child process bound strictly to loopback.
pub struct OllamaProcessManager {
    child: Mutex<Option<Child>>,
}

impl Default for OllamaProcessManager {
    fn default() -> Self {
        Self {
            child: Mutex::new(None),
        }
    }
}

impl OllamaProcessManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_managed_running(&self) -> bool {
        let mut guard = self.child.lock().expect("ollama child lock");
        if let Some(child) = guard.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                _ => {
                    *guard = None;
                }
            }
        }
        false
    }

    pub fn stop_managed(&self) {
        let mut guard = self.child.lock().expect("ollama child lock");
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub async fn status(
        &self,
        endpoint_url: &str,
        models_dir: &Path,
        default_models_dir: &Path,
        preferred_binary: Option<&str>,
    ) -> OllamaRuntimeStatus {
        let binary = detect_ollama_binary(preferred_binary);
        let managed = self.is_managed_running();

        match list_ollama_models(endpoint_url).await {
            Ok(models) => OllamaRuntimeStatus {
                binary_found: binary.is_some(),
                binary_path: binary.map(|p| p.display().to_string()),
                server_running: true,
                managed_by_app: managed,
                endpoint_url: endpoint_url.to_string(),
                models_dir: models_dir.display().to_string(),
                default_models_dir: default_models_dir.display().to_string(),
                installed_models: models,
                error_message: None,
            },
            Err(err) => OllamaRuntimeStatus {
                binary_found: binary.is_some(),
                binary_path: binary.map(|p| p.display().to_string()),
                server_running: false,
                managed_by_app: managed,
                endpoint_url: endpoint_url.to_string(),
                models_dir: models_dir.display().to_string(),
                default_models_dir: default_models_dir.display().to_string(),
                installed_models: vec![],
                error_message: Some(err.message),
            },
        }
    }

    /// Starts (or restarts) a loopback-only `ollama serve` process pointed at `models_dir`.
    /// If an external Ollama server is already listening and `restart == false`, connects to it directly.
    pub async fn ensure_started(
        &self,
        endpoint_url: &str,
        models_dir: &Path,
        default_models_dir: &Path,
        preferred_binary: Option<&str>,
        restart: bool,
    ) -> AppResult<OllamaRuntimeStatus> {
        let parsed = validate_loopback_url(endpoint_url)?;
        let host_port = format!(
            "{}:{}",
            parsed.host_str().unwrap_or("127.0.0.1"),
            parsed.port_or_known_default().unwrap_or(11434)
        );

        if restart {
            self.stop_managed();
        } else if list_ollama_models(endpoint_url).await.is_ok() {
            return Ok(self
                .status(endpoint_url, models_dir, default_models_dir, preferred_binary)
                .await);
        }

        let binary = detect_ollama_binary(preferred_binary).ok_or_else(|| {
            AppError::new(
                ErrorCode::LlmProviderError,
                "Ollama executable not found. Install Ollama or select the path to ollama.exe in AI Engine Settings.",
            )
            .with_ta("Ollama மென்பொருள் காணப்படவில்லை. Ollama-வை நிறுவவும் அல்லது ollama.exe பாதையைத் தேர்ந்தெடுக்கவும்.")
        })?;

        std::fs::create_dir_all(models_dir).map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!(
                    "Failed creating Ollama models directory '{}': {e}",
                    models_dir.display()
                ),
            )
        })?;

        let mut cmd = Command::new(&binary);
        cmd.arg("serve")
            .env("OLLAMA_MODELS", models_dir)
            .env("OLLAMA_HOST", &host_port)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn().map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Failed launching '{} serve': {e}", binary.display()),
            )
        })?;

        {
            let mut guard = self.child.lock().expect("ollama child lock");
            *guard = Some(child);
        }

        // Wait up to 8 seconds for loopback /api/tags to come online
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if list_ollama_models(endpoint_url).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        Ok(self
            .status(endpoint_url, models_dir, default_models_dir, preferred_binary)
            .await)
    }
}

impl Drop for OllamaProcessManager {
    fn drop(&mut self) {
        self.stop_managed();
    }
}
