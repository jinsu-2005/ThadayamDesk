//! Optional Google AI Studio (Gemini Developer API) adapter implementing `LlmService`.
//!
//! Security & Privacy Guarantees:
//! - Strictly opt-in (default provider remains 100% offline local Ollama).
//! - API key is sent ONLY via the `x-goog-api-key` HTTP header (never in URL query params).
//! - Endpoint host is restricted strictly to `generativelanguage.googleapis.com` (or loopback
//!   `127.0.0.1` / `localhost` for deterministic local testing).
//! - All outputs still pass through the identical `validate_and_enforce_guardrails` verifier
//!   (citation verification, unprompted legal filter, indicator framing, OCR notice).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::citations::{query_mentions_missing_phone, resolve_citations_from_content};
use crate::llm::guardrails::{
    is_legal_advice_requested, localized_ungrounded_refusal, validate_and_enforce_guardrails,
};
use crate::llm::prompts::build_evidence_context_block;
use crate::llm::service::{
    LlmProviderKind, LlmProviderMetadata, LlmRequest, LlmResponse, LlmService,
};

pub const DEFAULT_GEMINI_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-3.8-flash";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiConfig {
    pub endpoint_url: String,
    pub model_name: String,
    pub api_key: String,
    pub timeout_secs: u64,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            endpoint_url: DEFAULT_GEMINI_ENDPOINT.to_string(),
            model_name: DEFAULT_GEMINI_MODEL.to_string(),
            api_key: String::new(),
            timeout_secs: 90,
        }
    }
}

/// Validates that the Gemini endpoint targets ONLY official Google AI Studio
/// (`generativelanguage.googleapis.com`) or loopback (`127.0.0.1` / `localhost` for testing).
pub fn validate_gemini_endpoint(endpoint_url: &str) -> AppResult<reqwest::Url> {
    let parsed = reqwest::Url::parse(endpoint_url.trim()).map_err(|e| {
        AppError::validation("endpointUrl", format!("Invalid Gemini API URL: {e}"))
    })?;

    let host = parsed
        .host_str()
        .ok_or_else(|| AppError::validation("endpointUrl", "Gemini API URL must specify a host."))?;

    let is_official_google =
        parsed.scheme() == "https" && host.eq_ignore_ascii_case("generativelanguage.googleapis.com");

    let is_loopback = if host.eq_ignore_ascii_case("localhost") {
        true
    } else {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        bare.parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
    };

    if !is_official_google && !is_loopback {
        return Err(AppError::validation(
            "endpointUrl",
            format!(
                "Security restriction: Gemini API requests are permitted ONLY to https://generativelanguage.googleapis.com (got '{host}')."
            ),
        ));
    }

    Ok(parsed)
}

#[derive(Debug, Deserialize)]
struct GeminiGenerateResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    #[serde(default)]
    error: Option<GeminiApiError>,
}

#[derive(Debug, Deserialize)]
struct GeminiCandidate {
    #[serde(default)]
    content: Option<GeminiContent>,
}

#[derive(Debug, Deserialize)]
struct GeminiContent {
    #[serde(default)]
    parts: Vec<GeminiPart>,
}

#[derive(Debug, Deserialize)]
struct GeminiPart {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiApiError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    code: i32,
}

#[derive(Debug, Deserialize)]
struct GeminiModelsListResponse {
    #[serde(default)]
    models: Vec<GeminiModelEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModelEntry {
    name: String,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

/// Fetches available `generateContent`-capable Gemini models from Google AI Studio using the API key.
pub async fn list_gemini_models(endpoint_url: &str, api_key: &str) -> AppResult<(Vec<String>, u64)> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(AppError::validation(
            "geminiApiKey",
            "Google AI Studio API key is required.",
        ));
    }

    let base = validate_gemini_endpoint(endpoint_url)?;
    let url = format!("{}/models", base.as_str().trim_end_matches('/'));
    let started = Instant::now();

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Failed building Gemini HTTP client: {e}"),
            )
        })?;

    let resp = client
        .get(&url)
        .header("x-goog-api-key", key)
        .send()
        .await
        .map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Could not reach Google AI Studio API: {e}"),
            )
        })?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::new(
            ErrorCode::LlmProviderError,
            format!("Google AI Studio rejected API key or request (HTTP {status}): {body}"),
        ));
    }

    let parsed: GeminiModelsListResponse = resp.json().await.map_err(|e| {
        AppError::new(
            ErrorCode::LlmProviderError,
            format!("Invalid Gemini /models JSON response: {e}"),
        )
    })?;

    let mut names: Vec<String> = parsed
        .models
        .into_iter()
        .filter(|m| {
            m.supported_generation_methods
                .iter()
                .any(|s| s == "generateContent")
        })
        .map(|m| m.name.trim_start_matches("models/").to_string())
        .filter(|n| n.starts_with("gemini-"))
        .collect();

    names.sort();
    names.reverse();
    Ok((names, started.elapsed().as_millis() as u64))
}

pub struct GeminiLlmProvider {
    config: GeminiConfig,
    generate_url: String,
    client: reqwest::Client,
}

impl GeminiLlmProvider {
    pub fn new(config: GeminiConfig) -> AppResult<Self> {
        let base = validate_gemini_endpoint(&config.endpoint_url)?;
        if config.api_key.trim().is_empty() {
            return Err(AppError::validation(
                "geminiApiKey",
                "Google AI Studio API key is required when Gemini provider is selected.",
            ));
        }
        let model = config.model_name.trim().trim_start_matches("models/");
        if model.is_empty() {
            return Err(AppError::validation(
                "geminiModel",
                "Gemini model ID (e.g. gemini-3.8-flash) is required.",
            ));
        }

        let generate_url = format!(
            "{}/models/{}:generateContent",
            base.as_str().trim_end_matches('/'),
            model
        );

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs.max(10)))
            .build()
            .map_err(|e| {
                AppError::new(
                    ErrorCode::LlmProviderError,
                    format!("Failed initializing Gemini HTTPS client: {e}"),
                )
            })?;

        Ok(Self {
            config: GeminiConfig {
                model_name: model.to_string(),
                ..config
            },
            generate_url,
            client,
        })
    }

    pub fn build_request_payload(&self, req: &LlmRequest) -> Value {
        let evidence_block = build_evidence_context_block(&req.evidence_context);
        let mut system_text = req.system_prompt.clone();
        if !req.summaries.is_empty() {
            system_text.push_str("\n\nPrior Conversation Summary (Active Case Only):\n");
            system_text.push_str(&req.summaries.join("\n---\n"));
        }
        system_text.push_str("\n\n");
        system_text.push_str(&evidence_block);

        let mut contents: Vec<Value> = Vec::new();
        for turn in &req.history {
            let role = match turn.role.as_str() {
                "ASSISTANT" | "assistant" | "model" => "model",
                _ => "user",
            };
            contents.push(json!({
                "role": role,
                "parts": [{ "text": turn.content }]
            }));
        }
        contents.push(json!({
            "role": "user",
            "parts": [{ "text": req.user_message }]
        }));

        json!({
            "systemInstruction": {
                "parts": [{ "text": system_text }]
            },
            "contents": contents,
            "generationConfig": {
                "temperature": 0.1
            }
        })
    }
}

#[async_trait]
impl LlmService for GeminiLlmProvider {
    fn provider_info(&self) -> LlmProviderMetadata {
        LlmProviderMetadata {
            model_name: self.config.model_name.clone(),
            version: "google-ai-studio".to_string(),
            provider: LlmProviderKind::Gemini,
            license: "Google AI Studio API (Opt-in Cloud)".to_string(),
            sha256_hash: "0".repeat(64),
            endpoint_url: self.config.endpoint_url.clone(),
            num_ctx: 1_048_576,
            supports_tools: false,
            supports_think_disable: false,
        }
    }

    async fn generate(&self, req: LlmRequest) -> AppResult<LlmResponse> {
        if query_mentions_missing_phone(&req.user_message, &req.evidence_context) {
            return Ok(LlmResponse {
                content: localized_ungrounded_refusal(req.detected_language),
                language: req.detected_language,
                citations: vec![],
                tool_calls: vec![],
                is_legal_advisory: false,
                is_refusal: true,
                is_ocr_sourced: false,
                ocr_confidence: None,
                model_name: self.config.model_name.clone(),
                model_version: "google-ai-studio".to_string(),
            });
        }

        let payload = self.build_request_payload(&req);
        let resp = self
            .client
            .post(&self.generate_url)
            .header("x-goog-api-key", self.config.api_key.trim())
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                AppError::new(
                    ErrorCode::LlmProviderError,
                    format!("Google AI Studio request failed: {e}"),
                )
                .with_ta("Google AI Studio சேவையகத்தை அணுக முடியவில்லை.")
            })?;

        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::new(
                ErrorCode::LlmProviderError,
                format!("Google AI Studio returned HTTP {status}: {body_text}"),
            ));
        }

        let parsed: GeminiGenerateResponse = serde_json::from_str(&body_text).map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Invalid JSON from Google AI Studio: {e}"),
            )
        })?;

        if let Some(api_err) = parsed.error {
            return Err(AppError::new(
                ErrorCode::LlmProviderError,
                format!("Gemini API error ({}): {}", api_err.code, api_err.message),
            ));
        }

        let content = parsed
            .candidates
            .into_iter()
            .next()
            .and_then(|c| c.content)
            .map(|c| {
                c.parts
                    .into_iter()
                    .filter_map(|p| p.text)
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default()
            .trim()
            .to_string();

        if content.is_empty() {
            return Err(AppError::new(
                ErrorCode::LlmProviderError,
                "Google AI Studio returned an empty response.",
            ));
        }

        let citations = resolve_citations_from_content(&content, &req.evidence_context);
        let raw = LlmResponse {
            content,
            language: req.detected_language,
            citations,
            tool_calls: vec![],
            is_legal_advisory: is_legal_advice_requested(&req.user_message),
            is_refusal: false,
            is_ocr_sourced: false,
            ocr_confidence: None,
            model_name: self.config.model_name.clone(),
            model_version: "google-ai-studio".to_string(),
        };

        Ok(validate_and_enforce_guardrails(
            &req.user_message,
            raw,
            &req.evidence_context,
        ))
    }

    async fn generate_stream(
        &self,
        req: LlmRequest,
        on_chunk: Box<dyn Fn(String) + Send + Sync>,
    ) -> AppResult<LlmResponse> {
        let res = self.generate(req).await?;
        on_chunk(res.content.clone());
        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{CaseStatus, CdrRecord};
    use crate::llm::language::SupportedLanguage;
    use crate::llm::service::{CaseContextMetadata, CaseEvidenceContext};
    use chrono::{NaiveDate, Utc};
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    #[test]
    fn restricts_endpoint_to_official_google_or_loopback() {
        assert!(validate_gemini_endpoint(DEFAULT_GEMINI_ENDPOINT).is_ok());
        assert!(validate_gemini_endpoint("http://127.0.0.1:19999/v1beta").is_ok());
        assert!(validate_gemini_endpoint("https://evil.example.com/v1beta").is_err());
        assert!(validate_gemini_endpoint("http://generativelanguage.googleapis.com/v1beta").is_err());
    }

    #[tokio::test]
    async fn sends_api_key_header_and_resolves_grounded_citations() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req_text.to_ascii_lowercase().contains("x-goog-api-key: test-secret-key"),
                "expected x-goog-api-key header, got:\n{req_text}"
            );

            let body = r#"{"candidates":[{"content":{"parts":[{"text":"Verified night call from 9840144210 to 9443211890 [Jio_CDR_Sep2026.csv, Row 42]."}]}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            sock.shutdown().await.unwrap();
        });

        let provider = GeminiLlmProvider::new(GeminiConfig {
            endpoint_url: format!("http://{addr}/v1beta"),
            model_name: DEFAULT_GEMINI_MODEL.into(),
            api_key: "test-secret-key".into(),
            timeout_secs: 15,
        })
        .unwrap();

        let case_id = Uuid::new_v4();
        let file_id = Uuid::new_v4();
        let mut hashes = HashMap::new();
        hashes.insert(file_id, "d".repeat(64));

        let req = LlmRequest {
            case_id,
            user_message: "Show calls for 9840144210".into(),
            preferred_language: None,
            detected_language: SupportedLanguage::En,
            system_prompt: "System".into(),
            history: vec![],
            summaries: vec![],
            evidence_context: CaseEvidenceContext {
                case_meta: CaseContextMetadata {
                    case_id,
                    crime_number: "Cr.No. 45/2026".into(),
                    incident_date: NaiveDate::from_ymd_opt(2026, 9, 14).unwrap(),
                    police_station: "Chennai Cyber Crime PS".into(),
                    district: "Chennai".into(),
                    description: "UPI fraud".into(),
                    status: CaseStatus::Open,
                },
                evidence_files: vec![],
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
                    cell_id: None,
                    tower_location: None,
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
            },
            available_tools: vec![],
        };

        let out = provider.generate(req).await.unwrap();
        server.await.unwrap();

        assert!(!out.is_refusal);
        assert_eq!(out.citations.len(), 1);
        assert_eq!(out.citations[0].file_name, "Jio_CDR_Sep2026.csv");
        assert_eq!(out.citations[0].location, "Row 42");
    }
}
