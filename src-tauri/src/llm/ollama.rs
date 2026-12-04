//! Loopback-ONLY Ollama HTTP adapter (`http://127.0.0.1:11434/api/chat`).
//! Ready for Phase 5 `bonsai-2:9b` activation while strictly enforcing offline-only operation:
//! any non-loopback host URL is rejected at constructor time with `ErrorCode::ValidationError`.

use async_trait::async_trait;
use futures::StreamExt;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::contracts::{EvidenceRecordType, LlmToolCallRecord, SourceCitation};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::llm::guardrails::{is_legal_advice_requested, validate_and_enforce_guardrails};
use crate::llm::prompts::build_evidence_context_block;
use crate::llm::service::{
    CaseEvidenceContext, LlmProviderKind, LlmProviderMetadata, LlmRequest, LlmResponse, LlmService,
    LlmToolCatalog,
};

pub const DEFAULT_OLLAMA_ENDPOINT: &str = "http://127.0.0.1:11434";
pub const DEFAULT_OLLAMA_MODEL: &str = "bonsai-2:9b";
pub const MIN_OLLAMA_NUM_CTX: i32 = 4096;
pub const MAX_OLLAMA_NUM_CTX: i32 = 8192;

static INLINE_CITATION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[([^\[\],]+),\s*(Row\s+\d+|Page\s+\d+)\]").expect("valid citation regex")
});

/// Configuration for the loopback-only Ollama adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaConfig {
    pub endpoint_url: String,
    pub model_name: String,
    pub model_version: String,
    pub license: String,
    pub sha256_hash: String,
    pub num_ctx: i32,
    pub stream: bool,
    pub supports_tools: bool,
    pub supports_think_disable: bool,
    pub timeout_secs: u64,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            endpoint_url: DEFAULT_OLLAMA_ENDPOINT.to_string(),
            model_name: DEFAULT_OLLAMA_MODEL.to_string(),
            model_version: "9b".to_string(),
            license: "Apache-2.0".to_string(),
            sha256_hash: "0".repeat(64),
            num_ctx: MIN_OLLAMA_NUM_CTX,
            stream: true,
            supports_tools: true,
            supports_think_disable: false,
            timeout_secs: 120,
        }
    }
}

/// Strictly validates that an Ollama endpoint URL targets ONLY loopback (`127.0.0.1`, `localhost`, or `[::1]`).
pub fn validate_loopback_url(endpoint_url: &str) -> AppResult<reqwest::Url> {
    let trimmed = endpoint_url.trim();
    let parsed = reqwest::Url::parse(trimmed).map_err(|e| {
        AppError::validation("endpointUrl", format!("Invalid Ollama endpoint URL: {e}"))
            .with_ta("தவறான Ollama முகவரி (URL).")
    })?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::validation(
            "endpointUrl",
            format!(
                "Unsupported scheme '{}' for local Ollama endpoint; only http/https loopback is allowed.",
                parsed.scheme()
            ),
        ));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::validation(
            "endpointUrl",
            "Userinfo credentials are not permitted in local Ollama endpoint URL.",
        ));
    }

    let host = parsed.host_str().ok_or_else(|| {
        AppError::validation(
            "endpointUrl",
            "Ollama endpoint URL must specify a loopback host.",
        )
    })?;

    let is_loopback = if host.eq_ignore_ascii_case("localhost") {
        true
    } else {
        // Strip IPv6 brackets if present
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        bare.parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
    };

    if !is_loopback {
        return Err(AppError::validation(
            "endpointUrl",
            format!(
                "Offline-only security violation: non-loopback Ollama host '{host}' is forbidden. Only 127.0.0.1, localhost, or [::1] are permitted."
            ),
        )
        .with_ta(
            "ஆஃப்லைன் பாதுகாப்பு விதி மீறல்: உள்ளூர் loopback (127.0.0.1 / localhost) அல்லாத முகவரி அனுமதிக்கப்படாது.",
        ));
    }

    Ok(parsed)
}

#[derive(Debug, Deserialize)]
struct OllamaStreamChunk {
    #[serde(default)]
    message: Option<OllamaStreamMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaStreamMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Vec<OllamaRawToolCall>,
}

#[derive(Debug, Deserialize)]
struct OllamaRawToolCall {
    function: OllamaRawToolFunction,
}

#[derive(Debug, Deserialize)]
struct OllamaRawToolFunction {
    name: String,
    #[serde(default)]
    arguments: Value,
}

/// Local-only Ollama LLM adapter implementing `LlmService`.
pub struct OllamaLlmProvider {
    config: OllamaConfig,
    chat_url: reqwest::Url,
    client: reqwest::Client,
}

impl OllamaLlmProvider {
    /// Creates a new loopback-validated Ollama adapter.
    /// Rejects non-loopback endpoints and out-of-range `num_ctx` at constructor time.
    pub fn new(config: OllamaConfig) -> AppResult<Self> {
        let base_url = validate_loopback_url(&config.endpoint_url)?;

        if !(MIN_OLLAMA_NUM_CTX..=MAX_OLLAMA_NUM_CTX).contains(&config.num_ctx) {
            return Err(AppError::validation(
                "numCtx",
                format!(
                    "num_ctx must be between {MIN_OLLAMA_NUM_CTX} and {MAX_OLLAMA_NUM_CTX}, got {}.",
                    config.num_ctx
                ),
            ));
        }

        let mut chat_url = base_url;
        let path = chat_url.path().trim_end_matches('/');
        if !path.ends_with("/api/chat") {
            let next_path = if path.is_empty() {
                "/api/chat".to_string()
            } else {
                format!("{path}/api/chat")
            };
            chat_url.set_path(&next_path);
        }

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(config.timeout_secs.max(5)))
            .build()
            .map_err(|e| {
                AppError::new(
                    ErrorCode::LlmProviderError,
                    format!("Failed to initialize local HTTP client for Ollama: {e}"),
                )
            })?;

        Ok(Self {
            config,
            chat_url,
            client,
        })
    }

    pub fn config(&self) -> &OllamaConfig {
        &self.config
    }

    /// Builds the Ollama `/api/chat` JSON payload.
    /// Includes `"think": false` ONLY when `supports_think_disable == true`,
    /// and `"tools"` ONLY when `supports_tools == true`.
    pub fn build_chat_payload(&self, req: &LlmRequest, stream: bool) -> Value {
        let mut messages: Vec<Value> = Vec::new();
        messages.push(json!({
            "role": "system",
            "content": req.system_prompt
        }));

        if !req.summaries.is_empty() {
            messages.push(json!({
                "role": "system",
                "content": format!(
                    "Prior Conversation Summary (Active Case Only):\n{}",
                    req.summaries.join("\n---\n")
                )
            }));
        }

        let evidence_block = build_evidence_context_block(&req.evidence_context);
        messages.push(json!({
            "role": "system",
            "content": evidence_block
        }));

        for turn in &req.history {
            let role = match turn.role.as_str() {
                "ASSISTANT" | "assistant" => "assistant",
                "SYSTEM" | "system" => "system",
                _ => "user",
            };
            messages.push(json!({
                "role": role,
                "content": turn.content
            }));
        }

        messages.push(json!({
            "role": "user",
            "content": req.user_message
        }));

        let mut payload = json!({
            "model": self.config.model_name,
            "messages": messages,
            "stream": stream,
            "options": {
                "num_ctx": self.config.num_ctx,
                "temperature": 0.1
            }
        });

        if let Some(obj) = payload.as_object_mut() {
            if self.config.supports_tools && !req.available_tools.is_empty() {
                obj.insert(
                    "tools".to_string(),
                    Value::Array(LlmToolCatalog::to_ollama_tools_json(&req.available_tools)),
                );
            }
            if self.config.supports_think_disable {
                obj.insert("think".to_string(), Value::Bool(false));
            }
        }

        payload
    }

    /// Matches `[FileName, Row N]` / `[FileName, Page N]` tags emitted by the local model
    /// back to verified `SourceCitation` structs inside `CaseEvidenceContext`.
    fn resolve_citations_from_content(
        content: &str,
        ctx: &CaseEvidenceContext,
    ) -> Vec<SourceCitation> {
        let mut citations = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for cap in INLINE_CITATION_RE.captures_iter(content) {
            let file_name = cap[1].trim();
            let location = cap[2].trim();
            let key = format!("{file_name}|{location}");
            if !seen.insert(key) {
                continue;
            }

            // Match CDR
            if let Some(row_str) = location.strip_prefix("Row ") {
                if let Ok(row_num) = row_str.trim().parse::<i32>() {
                    if let Some(cdr) = ctx
                        .cdr_records
                        .iter()
                        .find(|r| r.file_name == file_name && r.source_row_number == row_num)
                    {
                        citations.push(SourceCitation {
                            citation_id: format!("cdr:{}:{}", cdr.evidence_file_id, cdr.id),
                            case_id: cdr.case_id,
                            crime_number: ctx.case_meta.crime_number.clone(),
                            evidence_file_id: cdr.evidence_file_id,
                            file_name: cdr.file_name.clone(),
                            sha256_hash: ctx.hash_for_file(cdr.evidence_file_id),
                            record_type: EvidenceRecordType::Cdr,
                            record_table: "cdr_records".into(),
                            record_id: cdr.id,
                            location: format!("Row {}", cdr.source_row_number),
                            snippet: format!(
                                "{} -> {} ({}, {}s)",
                                cdr.calling_number,
                                cdr.called_number,
                                cdr.call_type,
                                cdr.duration_seconds
                            ),
                            is_cross_case: false,
                            is_ocr_extract: None,
                            ocr_confidence: None,
                        });
                        continue;
                    }
                    if let Some(ipdr) = ctx
                        .ipdr_records
                        .iter()
                        .find(|r| r.file_name == file_name && r.source_row_number == row_num)
                    {
                        citations.push(SourceCitation {
                            citation_id: format!("ipdr:{}:{}", ipdr.evidence_file_id, ipdr.id),
                            case_id: ipdr.case_id,
                            crime_number: ctx.case_meta.crime_number.clone(),
                            evidence_file_id: ipdr.evidence_file_id,
                            file_name: ipdr.file_name.clone(),
                            sha256_hash: ctx.hash_for_file(ipdr.evidence_file_id),
                            record_type: EvidenceRecordType::Ipdr,
                            record_table: "ipdr_records".into(),
                            record_id: ipdr.id,
                            location: format!("Row {}", ipdr.source_row_number),
                            snippet: format!("{} -> {}", ipdr.source_ip, ipdr.destination_ip),
                            is_cross_case: false,
                            is_ocr_extract: None,
                            ocr_confidence: None,
                        });
                        continue;
                    }
                }
            }

            // Match CAF
            if let Some(caf) = ctx
                .caf_records
                .iter()
                .find(|r| r.file_name == file_name && r.source_row_or_page == location)
            {
                citations.push(SourceCitation {
                    citation_id: format!("caf:{}:{}", caf.evidence_file_id, caf.id),
                    case_id: caf.case_id,
                    crime_number: ctx.case_meta.crime_number.clone(),
                    evidence_file_id: caf.evidence_file_id,
                    file_name: caf.file_name.clone(),
                    sha256_hash: ctx.hash_for_file(caf.evidence_file_id),
                    record_type: EvidenceRecordType::Caf,
                    record_table: "caf_records".into(),
                    record_id: caf.id,
                    location: caf.source_row_or_page.clone(),
                    snippet: format!(
                        "CAF {} ({})",
                        caf.phone_number,
                        caf.subscriber_name.as_deref().unwrap_or("Unknown")
                    ),
                    is_cross_case: false,
                    is_ocr_extract: None,
                    ocr_confidence: None,
                });
                continue;
            }

            // Match Bank
            if let Some(bank) = ctx
                .bank_transactions
                .iter()
                .find(|r| r.file_name == file_name && r.source_row_or_page == location)
            {
                citations.push(SourceCitation {
                    citation_id: format!("bank:{}:{}", bank.evidence_file_id, bank.id),
                    case_id: bank.case_id,
                    crime_number: ctx.case_meta.crime_number.clone(),
                    evidence_file_id: bank.evidence_file_id,
                    file_name: bank.file_name.clone(),
                    sha256_hash: ctx.hash_for_file(bank.evidence_file_id),
                    record_type: EvidenceRecordType::BankStatement,
                    record_table: "bank_transactions".into(),
                    record_id: bank.id,
                    location: bank.source_row_or_page.clone(),
                    snippet: bank.narration.clone(),
                    is_cross_case: false,
                    is_ocr_extract: None,
                    ocr_confidence: None,
                });
                continue;
            }

            // Match OCR
            if let Some(page_str) = location.strip_prefix("Page ") {
                if let Ok(page_num) = page_str.trim().parse::<i32>() {
                    if let Some(ocr) = ctx
                        .ocr_extracts
                        .iter()
                        .find(|r| r.file_name == file_name && r.page_number == page_num)
                    {
                        citations.push(SourceCitation {
                            citation_id: format!(
                                "ocr:{}:{}",
                                ocr.evidence_file_id, ocr.page_number
                            ),
                            case_id: ocr.case_id,
                            crime_number: ctx.case_meta.crime_number.clone(),
                            evidence_file_id: ocr.evidence_file_id,
                            file_name: ocr.file_name.clone(),
                            sha256_hash: ocr.sha256_hash.clone(),
                            record_type: EvidenceRecordType::Other,
                            record_table: "ocr_extracts".into(),
                            record_id: ocr.page_number as i64,
                            location: format!("Page {}", ocr.page_number),
                            snippet: ocr.extracted_text.chars().take(120).collect(),
                            is_cross_case: false,
                            is_ocr_extract: Some(true),
                            ocr_confidence: Some(ocr.confidence_score),
                        });
                        continue;
                    }
                }
            }

            // Match cross-case citations
            if let Some(m) = ctx.cross_case_matches.iter().find(|m| {
                (m.source_citation.file_name == file_name && m.source_citation.location == location)
                    || (m.matched_citation.file_name == file_name
                        && m.matched_citation.location == location)
            }) {
                let c = if m.matched_citation.file_name == file_name
                    && m.matched_citation.location == location
                {
                    m.matched_citation.clone()
                } else {
                    m.source_citation.clone()
                };
                citations.push(c);
            }
        }

        citations
    }

    async fn execute_chat(
        &self,
        req: LlmRequest,
        stream: bool,
        on_chunk: Option<Box<dyn Fn(String) + Send + Sync>>,
    ) -> AppResult<LlmResponse> {
        let started = Instant::now();
        let payload = self.build_chat_payload(&req, stream);

        let resp = self
            .client
            .post(self.chat_url.clone())
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                AppError::new(
                    ErrorCode::LlmProviderError,
                    format!(
                        "Local Ollama server at {} unreachable: {e}",
                        self.config.endpoint_url
                    ),
                )
                .with_ta("உள்ளூர் Ollama சேவையகத்தை இணைக்க முடியவில்லை.")
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(AppError::new(
                ErrorCode::LlmProviderError,
                format!("Local Ollama returned HTTP {status}: {err_body}"),
            ));
        }

        let mut content = String::new();
        let mut tool_calls: Vec<LlmToolCallRecord> = Vec::new();

        if stream {
            let mut byte_stream = resp.bytes_stream();
            let mut line_buf = String::new();

            while let Some(chunk_res) = byte_stream.next().await {
                let bytes = chunk_res.map_err(|e| {
                    AppError::new(
                        ErrorCode::LlmProviderError,
                        format!("Error reading Ollama NDJSON stream: {e}"),
                    )
                })?;
                let text = String::from_utf8_lossy(&bytes);
                line_buf.push_str(&text);

                while let Some(nl_idx) = line_buf.find('\n') {
                    let line = line_buf[..nl_idx].trim().to_string();
                    line_buf.drain(..=nl_idx);
                    if line.is_empty() {
                        continue;
                    }
                    self.process_ndjson_line(
                        &line,
                        &mut content,
                        &mut tool_calls,
                        started,
                        on_chunk.as_deref(),
                    )?;
                }
            }

            let remaining = line_buf.trim();
            if !remaining.is_empty() {
                self.process_ndjson_line(
                    remaining,
                    &mut content,
                    &mut tool_calls,
                    started,
                    on_chunk.as_deref(),
                )?;
            }
        } else {
            let body_text = resp.text().await.map_err(|e| {
                AppError::new(
                    ErrorCode::LlmProviderError,
                    format!("Failed reading Ollama JSON response: {e}"),
                )
            })?;
            self.process_ndjson_line(
                body_text.trim(),
                &mut content,
                &mut tool_calls,
                started,
                on_chunk.as_deref(),
            )?;
        }

        let citations = Self::resolve_citations_from_content(&content, &req.evidence_context);
        let raw_response = LlmResponse {
            content,
            language: req.detected_language,
            citations,
            tool_calls,
            is_legal_advisory: is_legal_advice_requested(&req.user_message),
            is_refusal: false,
            is_ocr_sourced: false,
            ocr_confidence: None,
            model_name: self.config.model_name.clone(),
            model_version: self.config.model_version.clone(),
        };

        Ok(validate_and_enforce_guardrails(
            &req.user_message,
            raw_response,
            &req.evidence_context,
        ))
    }

    fn process_ndjson_line(
        &self,
        line: &str,
        content: &mut String,
        tool_calls: &mut Vec<LlmToolCallRecord>,
        started: Instant,
        on_chunk: Option<&(dyn Fn(String) + Send + Sync)>,
    ) -> AppResult<()> {
        let parsed: OllamaStreamChunk = serde_json::from_str(line).map_err(|e| {
            AppError::new(
                ErrorCode::LlmProviderError,
                format!("Invalid NDJSON chunk from Ollama: {e}"),
            )
        })?;

        if let Some(err_msg) = parsed.error {
            return Err(AppError::new(
                ErrorCode::LlmProviderError,
                format!("Ollama error: {err_msg}"),
            ));
        }

        if let Some(msg) = parsed.message {
            if !msg.content.is_empty() {
                content.push_str(&msg.content);
                if let Some(cb) = on_chunk {
                    cb(msg.content);
                }
            }
            for raw_tc in msg.tool_calls {
                let args = if raw_tc.function.arguments.is_object() {
                    raw_tc.function.arguments
                } else {
                    json!({})
                };
                LlmToolCatalog::validate_tool_call(&raw_tc.function.name, &args)?;
                tool_calls.push(LlmToolCallRecord {
                    tool_name: raw_tc.function.name,
                    arguments: args,
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                });
            }
        }

        let _ = parsed.done;
        Ok(())
    }
}

#[async_trait]
impl LlmService for OllamaLlmProvider {
    fn provider_info(&self) -> LlmProviderMetadata {
        LlmProviderMetadata {
            model_name: self.config.model_name.clone(),
            version: self.config.model_version.clone(),
            provider: LlmProviderKind::Ollama,
            license: self.config.license.clone(),
            sha256_hash: self.config.sha256_hash.clone(),
            endpoint_url: self.config.endpoint_url.clone(),
            num_ctx: self.config.num_ctx,
            supports_tools: self.config.supports_tools,
            supports_think_disable: self.config.supports_think_disable,
        }
    }

    async fn generate(&self, req: LlmRequest) -> AppResult<LlmResponse> {
        self.execute_chat(req, false, None).await
    }

    async fn generate_stream(
        &self,
        req: LlmRequest,
        on_chunk: Box<dyn Fn(String) + Send + Sync>,
    ) -> AppResult<LlmResponse> {
        self.execute_chat(req, self.config.stream, Some(on_chunk))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{CaseStatus, CdrRecord};
    use crate::llm::language::SupportedLanguage;
    use crate::llm::service::CaseContextMetadata;
    use chrono::{NaiveDate, Utc};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    #[test]
    fn rejects_non_loopback_hosts() {
        for bad in [
            "https://api.openai.com/v1",
            "http://192.168.1.5:11434",
            "http://10.0.0.12:11434",
            "http://0.0.0.0:11434",
            "http://127.0.0.1@evil.example.com:11434",
        ] {
            let cfg = OllamaConfig {
                endpoint_url: bad.to_string(),
                ..Default::default()
            };
            let res = OllamaLlmProvider::new(cfg);
            assert!(res.is_err(), "should reject {bad}");
            assert_eq!(res.err().unwrap().code, ErrorCode::ValidationError);
        }

        for good in [
            "http://127.0.0.1:11434",
            "http://localhost:11434",
            "http://[::1]:11434",
        ] {
            let cfg = OllamaConfig {
                endpoint_url: good.to_string(),
                ..Default::default()
            };
            assert!(OllamaLlmProvider::new(cfg).is_ok(), "should allow {good}");
        }
    }

    #[test]
    fn conditionally_includes_think_and_tools_in_payload() {
        let cfg_with = OllamaConfig {
            supports_tools: true,
            supports_think_disable: true,
            num_ctx: 6144,
            ..Default::default()
        };
        let p_with = OllamaLlmProvider::new(cfg_with).unwrap();

        let cfg_without = OllamaConfig {
            supports_tools: false,
            supports_think_disable: false,
            num_ctx: 4096,
            ..Default::default()
        };
        let p_without = OllamaLlmProvider::new(cfg_without).unwrap();

        let req = LlmRequest {
            case_id: Uuid::new_v4(),
            user_message: "Show calls".into(),
            preferred_language: None,
            detected_language: SupportedLanguage::En,
            system_prompt: "System".into(),
            history: vec![],
            summaries: vec![],
            evidence_context: CaseEvidenceContext {
                case_meta: CaseContextMetadata {
                    case_id: Uuid::new_v4(),
                    crime_number: "CR/1".into(),
                    incident_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                    police_station: "PS".into(),
                    district: "Chennai".into(),
                    description: "Desc".into(),
                    status: CaseStatus::Open,
                },
                evidence_files: vec![],
                file_hashes: HashMap::new(),
                cdr_records: vec![],
                ipdr_records: vec![],
                caf_records: vec![],
                bank_transactions: vec![],
                ocr_extracts: vec![],
                cross_case_matches: vec![],
                pattern_indicators: vec![],
            },
            available_tools: LlmToolCatalog::all_tools(),
        };

        let payload_with = p_with.build_chat_payload(&req, true);
        assert_eq!(payload_with["think"], json!(false));
        assert!(payload_with.get("tools").is_some());
        assert_eq!(payload_with["options"]["num_ctx"], json!(6144));

        let payload_without = p_without.build_chat_payload(&req, true);
        assert!(payload_without.get("think").is_none());
        assert!(payload_without.get("tools").is_none());
    }

    #[tokio::test]
    async fn streams_ndjson_and_tool_calls_from_local_loopback_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let _ = socket.read(&mut buf).await;

            let body = concat!(
                "{\"message\":{\"role\":\"assistant\",\"content\":\"Found outgoing call \",\"tool_calls\":[{\"function\":{\"name\":\"query_cdr\",\"arguments\":{\"phoneNumber\":\"9876543210\"}}}]},\"done\":false}\n",
                "{\"message\":{\"role\":\"assistant\",\"content\":\"to 9840112233 [cdr_test.csv, Row 5].\"},\"done\":true}\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        });

        let provider = OllamaLlmProvider::new(OllamaConfig {
            endpoint_url: format!("http://{addr}"),
            supports_tools: true,
            supports_think_disable: true,
            ..Default::default()
        })
        .unwrap();

        let case_id = Uuid::new_v4();
        let file_id = Uuid::new_v4();
        let mut hashes = HashMap::new();
        hashes.insert(file_id, "c".repeat(64));

        let req = LlmRequest {
            case_id,
            user_message: "Show CDR calls for 9876543210".into(),
            preferred_language: None,
            detected_language: SupportedLanguage::En,
            system_prompt: "System".into(),
            history: vec![],
            summaries: vec![],
            evidence_context: CaseEvidenceContext {
                case_meta: CaseContextMetadata {
                    case_id,
                    crime_number: "CR/2026/77".into(),
                    incident_date: NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
                    police_station: "Cyber PS".into(),
                    district: "Chennai".into(),
                    description: "Test".into(),
                    status: CaseStatus::Open,
                },
                evidence_files: vec![],
                file_hashes: hashes,
                cdr_records: vec![CdrRecord {
                    id: 5,
                    case_id,
                    evidence_file_id: file_id,
                    file_name: "cdr_test.csv".into(),
                    source_row_number: 5,
                    calling_number: "9876543210".into(),
                    called_number: "9840112233".into(),
                    call_timestamp: Utc::now(),
                    duration_seconds: 120,
                    call_type: "OUT".into(),
                    imei: None,
                    imsi: None,
                    cell_id: None,
                    tower_location: None,
                    operator: Some("Airtel".into()),
                    raw_calling_number: "9876543210".into(),
                    raw_called_number: "9840112233".into(),
                    is_duplicate: false,
                }],
                ipdr_records: vec![],
                caf_records: vec![],
                bank_transactions: vec![],
                ocr_extracts: vec![],
                cross_case_matches: vec![],
                pattern_indicators: vec![],
            },
            available_tools: LlmToolCatalog::all_tools(),
        };

        let streamed = Arc::new(Mutex::new(Vec::<String>::new()));
        let streamed_clone = Arc::clone(&streamed);
        let result = provider
            .generate_stream(
                req,
                Box::new(move |chunk| {
                    streamed_clone.lock().unwrap().push(chunk);
                }),
            )
            .await
            .unwrap();

        server.await.unwrap();

        assert!(!result.is_refusal);
        assert_eq!(result.citations.len(), 1);
        assert_eq!(result.citations[0].file_name, "cdr_test.csv");
        assert_eq!(result.citations[0].location, "Row 5");
        assert_eq!(result.tool_calls.len(), 1);
        assert_eq!(result.tool_calls[0].tool_name, "query_cdr");
        assert_eq!(streamed.lock().unwrap().len(), 2);
    }
}
