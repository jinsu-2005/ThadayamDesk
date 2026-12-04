//! Deterministic grounded Mock LLM provider used for offline development & Phases 0–4 testing.
//! Supports English (`en`), Tamil (`ta`), and mixed Tanglish (`ta-en`), multi-turn follow-up
//! context resolution strictly within the active case, "what next?" leads, case summaries,
//! on-demand legal provisions with mandatory Legal Cell disclaimer, document generation tool
//! handoff (`prepare_document_request`), OCR disclosure, and strict zero-fabrication refusals.

use async_trait::async_trait;
use chrono::{Datelike, Duration, Timelike};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::contracts::{
    BankTransactionRecord, CafRecord, CdrRecord, EvidenceFileStatus, EvidenceRecordType,
    IpdrRecord, LlmToolCallRecord, SourceCitation, MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
    MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
};
use crate::error::AppResult;
use crate::llm::guardrails::{
    is_legal_advice_requested, localized_ungrounded_refusal, validate_and_enforce_guardrails,
};
use crate::llm::language::SupportedLanguage;
use crate::llm::service::{
    CaseEvidenceContext, LlmProviderKind, LlmProviderMetadata, LlmRequest, LlmResponse, LlmService,
    OcrExtractSnapshot,
};

pub const MOCK_MODEL_NAME: &str = "mock-deterministic";
pub const MOCK_MODEL_VERSION: &str = "1.0.0";
pub const MOCK_MODEL_LICENSE: &str = "Internal-Test-Deterministic";

static PHONE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:\+?91[\s\-]?)?([6-9]\d{9})\b").expect("valid phone regex"));
static IP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").expect("valid ipv4 regex"));
static ACCOUNT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b\d{11,18}\b").expect("valid bank account regex"));

#[derive(Debug, Clone, Default)]
pub struct MockLlmProvider;

impl MockLlmProvider {
    pub fn new() -> Self {
        Self
    }

    pub fn deterministic_sha256() -> String {
        let mut hasher = Sha256::new();
        hasher.update(format!("{MOCK_MODEL_NAME}:{MOCK_MODEL_VERSION}"));
        hex::encode(hasher.finalize())
    }

    fn extract_phones(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for cap in PHONE_RE.captures_iter(text) {
            let num = cap[1].to_string();
            if !out.contains(&num) {
                out.push(num);
            }
        }
        out
    }

    fn extract_ips(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for m in IP_RE.find_iter(text) {
            let ip = m.as_str().to_string();
            if !out.contains(&ip) {
                out.push(ip);
            }
        }
        out
    }

    fn extract_accounts(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for m in ACCOUNT_RE.find_iter(text) {
            let acct = m.as_str().to_string();
            if !out.contains(&acct) {
                out.push(acct);
            }
        }
        out
    }

    /// Resolves a phone number referenced in earlier turns or summaries of THIS case ONLY (FR-7.5, FR-11.3).
    fn resolve_phone_from_case_history(req: &LlmRequest) -> Option<String> {
        for turn in req.history.iter().rev() {
            let phones = Self::extract_phones(&turn.content);
            if let Some(first) = phones.into_iter().next() {
                return Some(first);
            }
        }
        for summary in req.summaries.iter().rev() {
            let phones = Self::extract_phones(summary);
            if let Some(first) = phones.into_iter().next() {
                return Some(first);
            }
        }
        None
    }

    fn is_followup_query(lower: &str, raw: &str) -> bool {
        let en_cues = [
            "same number",
            "that number",
            "this number",
            "previous number",
            "last month",
            "earlier month",
            "prior month",
            "what about",
            "and for it",
            "athe number",
            "adhe number",
            "kadantha maatham",
            "kadantha madham",
        ];
        if en_cues.iter().any(|c| lower.contains(c)) {
            return true;
        }
        let ta_cues = ["அதே எண்", "அதே எண்ணிற்கு", "அந்த எண்", "கடந்த மாதம்"];
        ta_cues.iter().any(|c| raw.contains(c))
    }

    fn wants_last_month(lower: &str, raw: &str) -> bool {
        lower.contains("last month")
            || lower.contains("previous month")
            || lower.contains("prior month")
            || lower.contains("kadantha maatham")
            || lower.contains("kadantha madham")
            || raw.contains("கடந்த மாதம்")
    }

    fn wants_night_calls(lower: &str, raw: &str) -> bool {
        lower.contains("night")
            || lower.contains("late")
            || lower.contains("midnight")
            || lower.contains("iravu")
            || lower.contains("iravil")
            || raw.contains("இரவு")
    }

    fn is_document_request(lower: &str, raw: &str) -> bool {
        let doc_verbs = [
            "generate",
            "prepare",
            "draft",
            "create",
            "write",
            "thayari",
            "தயாரி",
            "உருவாக்கு",
        ];
        let doc_nouns = [
            "notice",
            "letter",
            "requisition",
            "email",
            "freeze request",
            "நோட்டீஸ்",
            "அறிவிப்பு",
            "கடிதம்",
            "மின்னஞ்சல்",
        ];
        let has_noun = doc_nouns
            .iter()
            .any(|n| lower.contains(n) || raw.contains(n));
        let has_verb = doc_verbs
            .iter()
            .any(|v| lower.contains(v) || raw.contains(v));
        has_noun && (has_verb || lower.contains("notice to") || raw.contains("-க்கு நோட்டீஸ்"))
    }

    fn is_next_steps_query(lower: &str, raw: &str) -> bool {
        lower.contains("what next")
            || lower.contains("next step")
            || lower.contains("suggest")
            || lower.contains("investigative lead")
            || lower.contains("leads")
            || lower.contains("aduthu enna")
            || lower.contains("adutha nadavadikkai")
            || raw.contains("அடுத்து என்ன")
            || raw.contains("அடுத்த நடவடிக்கை")
    }

    fn is_case_summary_query(lower: &str, raw: &str) -> bool {
        lower.contains("summarize")
            || lower.contains("summarise")
            || lower.contains("case summary")
            || lower.contains("summary of")
            || lower.contains("overview")
            || lower.contains("brief")
            || lower.contains("surukkam")
            || raw.contains("வழக்கு சுருக்கம்")
            || raw.contains("சுருக்கம்")
    }

    fn is_cross_case_query(lower: &str, raw: &str) -> bool {
        lower.contains("cross case")
            || lower.contains("cross-case")
            || lower.contains("linked case")
            || lower.contains("other case")
            || raw.contains("தொடர்புடைய வழக்கு")
            || raw.contains("பிற வழக்கு")
    }

    fn is_pattern_query(lower: &str, raw: &str) -> bool {
        lower.contains("pattern")
            || lower.contains("anomal")
            || lower.contains("suspicious")
            || lower.contains("forwarding")
            || lower.contains("spike")
            || lower.contains("correlat")
            || raw.contains("முறைமை")
            || raw.contains("சந்தேக")
    }

    fn is_top_contacts_query(lower: &str, raw: &str) -> bool {
        lower.contains("top contact")
            || lower.contains("frequent")
            || lower.contains("most called")
            || lower.contains("most contacted")
            || raw.contains("அதிகம் தொடர்பு")
            || raw.contains("முக்கிய தொடர்பு")
    }

    fn is_night_ist(ts: chrono::DateTime<chrono::Utc>) -> bool {
        let ist = ts + Duration::minutes(330);
        let hour = ist.hour();
        hour >= 22 || hour < 5
    }

    fn cdr_citation(ctx: &CaseEvidenceContext, r: &CdrRecord) -> SourceCitation {
        SourceCitation {
            citation_id: format!("cdr:{}:{}", r.evidence_file_id, r.id),
            case_id: r.case_id,
            crime_number: ctx.case_meta.crime_number.clone(),
            evidence_file_id: r.evidence_file_id,
            file_name: r.file_name.clone(),
            sha256_hash: ctx.hash_for_file(r.evidence_file_id),
            record_type: EvidenceRecordType::Cdr,
            record_table: "cdr_records".into(),
            record_id: r.id,
            location: format!("Row {}", r.source_row_number),
            snippet: format!(
                "{} -> {} | {} | {}s | {}",
                r.calling_number,
                r.called_number,
                r.call_timestamp.format("%Y-%m-%d %H:%M UTC"),
                r.duration_seconds,
                r.call_type
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }

    fn caf_citation(ctx: &CaseEvidenceContext, r: &CafRecord) -> SourceCitation {
        SourceCitation {
            citation_id: format!("caf:{}:{}", r.evidence_file_id, r.id),
            case_id: r.case_id,
            crime_number: ctx.case_meta.crime_number.clone(),
            evidence_file_id: r.evidence_file_id,
            file_name: r.file_name.clone(),
            sha256_hash: ctx.hash_for_file(r.evidence_file_id),
            record_type: EvidenceRecordType::Caf,
            record_table: "caf_records".into(),
            record_id: r.id,
            location: r.source_row_or_page.clone(),
            snippet: format!(
                "CAF {} — {} ({})",
                r.phone_number,
                r.subscriber_name.as_deref().unwrap_or("Unknown"),
                r.operator.as_deref().unwrap_or("Unknown")
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }

    fn ipdr_citation(ctx: &CaseEvidenceContext, r: &IpdrRecord) -> SourceCitation {
        SourceCitation {
            citation_id: format!("ipdr:{}:{}", r.evidence_file_id, r.id),
            case_id: r.case_id,
            crime_number: ctx.case_meta.crime_number.clone(),
            evidence_file_id: r.evidence_file_id,
            file_name: r.file_name.clone(),
            sha256_hash: ctx.hash_for_file(r.evidence_file_id),
            record_type: EvidenceRecordType::Ipdr,
            record_table: "ipdr_records".into(),
            record_id: r.id,
            location: format!("Row {}", r.source_row_number),
            snippet: format!(
                "{} -> {} (PubIP: {})",
                r.source_ip,
                r.destination_ip,
                r.public_ip.as_deref().unwrap_or("N/A")
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }

    fn bank_citation(ctx: &CaseEvidenceContext, r: &BankTransactionRecord) -> SourceCitation {
        let amt = if let Some(d) = r.debit_amount {
            format!("Debit INR {:.2}", d)
        } else if let Some(c) = r.credit_amount {
            format!("Credit INR {:.2}", c)
        } else {
            "INR 0.00".into()
        };
        SourceCitation {
            citation_id: format!("bank:{}:{}", r.evidence_file_id, r.id),
            case_id: r.case_id,
            crime_number: ctx.case_meta.crime_number.clone(),
            evidence_file_id: r.evidence_file_id,
            file_name: r.file_name.clone(),
            sha256_hash: ctx.hash_for_file(r.evidence_file_id),
            record_type: EvidenceRecordType::BankStatement,
            record_table: "bank_transactions".into(),
            record_id: r.id,
            location: r.source_row_or_page.clone(),
            snippet: format!(
                "{} | {} | {} | {}",
                r.txn_date.format("%Y-%m-%d"),
                amt,
                r.mode.as_deref().unwrap_or("OTHER"),
                r.narration
            ),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        }
    }

    fn ocr_citation(ctx: &CaseEvidenceContext, r: &OcrExtractSnapshot) -> SourceCitation {
        SourceCitation {
            citation_id: format!("ocr:{}:{}", r.evidence_file_id, r.page_number),
            case_id: r.case_id,
            crime_number: ctx.case_meta.crime_number.clone(),
            evidence_file_id: r.evidence_file_id,
            file_name: r.file_name.clone(),
            sha256_hash: r.sha256_hash.clone(),
            record_type: EvidenceRecordType::Other,
            record_table: "ocr_extracts".into(),
            record_id: r.page_number as i64,
            location: format!("Page {}", r.page_number),
            snippet: r.extracted_text.chars().take(120).collect(),
            is_cross_case: false,
            is_ocr_extract: Some(true),
            ocr_confidence: Some(r.confidence_score),
        }
    }

    fn detect_target_org(lower: &str) -> Option<String> {
        let orgs = [
            ("airtel", "Airtel"),
            ("jio", "Reliance Jio"),
            ("vodafone", "Vodafone Idea (Vi)"),
            ("bsnl", "BSNL"),
            ("sbi", "State Bank of India (SBI)"),
            ("hdfc", "HDFC Bank"),
            ("icici", "ICICI Bank"),
            ("axis", "Axis Bank"),
            ("indian bank", "Indian Bank"),
            ("canara", "Canara Bank"),
            ("iob", "Indian Overseas Bank"),
        ];
        for (needle, display) in orgs {
            if lower.contains(needle) {
                return Some(display.to_string());
            }
        }
        // Check standalone "vi"
        if lower
            .split_whitespace()
            .any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == "vi")
        {
            return Some("Vodafone Idea (Vi)".to_string());
        }
        None
    }

    fn build_response(
        lang: SupportedLanguage,
        content: String,
        citations: Vec<SourceCitation>,
        tool_calls: Vec<LlmToolCallRecord>,
        is_legal_advisory: bool,
        is_refusal: bool,
    ) -> LlmResponse {
        LlmResponse {
            content,
            language: lang,
            citations,
            tool_calls,
            is_legal_advisory,
            is_refusal,
            is_ocr_sourced: false,
            ocr_confidence: None,
            model_name: MOCK_MODEL_NAME.to_string(),
            model_version: MOCK_MODEL_VERSION.to_string(),
        }
    }

    fn handle_document_request(req: &LlmRequest, started: Instant) -> LlmResponse {
        let lower = req.user_message.to_ascii_lowercase();
        let lang = req.detected_language;
        let org = Self::detect_target_org(&lower).unwrap_or_else(|| "Telecom Operator".to_string());
        let category = if lower.contains("email") || req.user_message.contains("மின்னஞ்சல்")
        {
            "EMAIL_DRAFT"
        } else if lower.contains("report") || req.user_message.contains("அறிக்கை") {
            "REPORT"
        } else {
            "LETTER"
        };

        let phone = Self::extract_phones(&req.user_message)
            .into_iter()
            .next()
            .or_else(|| Self::resolve_phone_from_case_history(req))
            .or_else(|| {
                req.evidence_context
                    .cdr_records
                    .first()
                    .map(|r| r.calling_number.clone())
            });
        let account = Self::extract_accounts(&req.user_message)
            .into_iter()
            .next()
            .or_else(|| {
                req.evidence_context
                    .bank_transactions
                    .first()
                    .and_then(|b| b.account_number.clone())
            });

        let title = match category {
            "EMAIL_DRAFT" => format!("{org} Freeze and KYC Request"),
            "REPORT" => format!(
                "Case Summary Report {}",
                req.evidence_context.case_meta.crime_number
            ),
            _ => format!("Notice to {org}"),
        };

        let mut args = json!({
            "category": category,
            "targetOrg": org,
            "title": title,
            "language": lang.as_str(),
        });
        if let Some(p) = &phone {
            args["targetPhone"] = json!(p);
        }
        if let Some(a) = &account {
            args["accountNumber"] = json!(a);
        }

        let mut citations = Vec::new();
        if let Some(p) = &phone {
            if let Some(r) = req
                .evidence_context
                .cdr_records
                .iter()
                .find(|r| r.calling_number == *p || r.called_number == *p)
            {
                citations.push(Self::cdr_citation(&req.evidence_context, r));
            }
        }

        let cite_suffix = citations
            .first()
            .map(|c| format!(" [{}, {}]", c.file_name, c.location))
            .unwrap_or_default();

        let content = match lang {
            SupportedLanguage::En => format!(
                "Prepared a {category} document request titled \"{title}\" addressed to {org} for Case {} (target phone: {}){cite_suffix}. Review and confirm any required template fields before generating the final file.",
                req.evidence_context.case_meta.crime_number,
                phone.as_deref().unwrap_or("to be specified")
            ),
            SupportedLanguage::Ta => format!(
                "வழக்கு {} தொடர்பாக {org} நிறுவனத்திற்கான \"{title}\" ({category}) ஆவணக் கோரிக்கை தயார் செய்யப்பட்டுள்ளது (தொலைபேசி எண்: {}){cite_suffix}. இறுதி ஆவணத்தை உருவாக்குவதற்கு முன் தேவையான புலங்களைச் சரிபார்க்கவும்.",
                req.evidence_context.case_meta.crime_number,
                phone.as_deref().unwrap_or("குறிப்பிடப்பட வேண்டும்")
            ),
            SupportedLanguage::TaEn => format!(
                "Case {} -க்கு {org} நிறுவனத்திற்கான \"{title}\" ({category}) document request தயார் செய்யப்பட்டுள்ளது (target phone: {}){cite_suffix}. Final file generate செய்வதற்கு முன் template fields-ஐ verify செய்யவும்.",
                req.evidence_context.case_meta.crime_number,
                phone.as_deref().unwrap_or("to be specified")
            ),
        };

        let tc = LlmToolCallRecord {
            tool_name: "prepare_document_request".to_string(),
            arguments: args,
            result_row_count: citations.len(),
            execution_ms: started.elapsed().as_millis() as u64,
        };

        Self::build_response(lang, content, citations, vec![tc], false, false)
    }

    fn handle_legal_advisory(req: &LlmRequest, started: Instant) -> LlmResponse {
        let ctx = &req.evidence_context;
        let lang = req.detected_language;

        if !ctx.has_any_records() && ctx.evidence_files.is_empty() {
            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "get_case_summary".into(),
                    arguments: json!({}),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        let mut citations = Vec::new();
        let mut lines = Vec::new();

        if let Some(cdr) = ctx.cdr_records.first() {
            citations.push(Self::cdr_citation(ctx, cdr));
        }
        if let Some(bank) = ctx.bank_transactions.first() {
            citations.push(Self::bank_citation(ctx, bank));
        }
        if let Some(caf) = ctx.caf_records.first() {
            citations.push(Self::caf_citation(ctx, caf));
        }
        if let Some(ipdr) = ctx.ipdr_records.first() {
            citations.push(Self::ipdr_citation(ctx, ipdr));
        }
        if let Some(ocr) = ctx.ocr_extracts.first() {
            citations.push(Self::ocr_citation(ctx, ocr));
        }

        let primary_cite = citations
            .first()
            .map(|c| format!("[{}, {}]", c.file_name, c.location))
            .unwrap_or_default();
        let bank_cite = ctx
            .bank_transactions
            .first()
            .map(|b| format!("[{}, {}]", b.file_name, b.source_row_or_page))
            .unwrap_or_else(|| primary_cite.clone());

        let has_bank = !ctx.bank_transactions.is_empty();
        let has_telecom = !ctx.cdr_records.is_empty() || !ctx.ipdr_records.is_empty();
        let has_rapid_money = ctx.bank_transactions.len() >= 2;

        match lang {
            SupportedLanguage::En => {
                lines.push(format!(
                    "Applicable Legal Provisions (Grounded in Case {} Evidence):",
                    ctx.case_meta.crime_number
                ));
                if has_telecom || has_bank {
                    lines.push(format!(
                        "- Information Technology Act, 2000 — Section 66C (Identity Theft) & Section 66D (Cheating by Personation using Computer Resource): relevant where telecom/digital impersonation is linked to disputed transfers {primary_cite}."
                    ));
                    lines.push(format!(
                        "- Bharatiya Nyaya Sanhita (BNS), 2023 — Section 318 (Cheating, corresponding to IPC Sec 420) & Section 319 (Cheating by Personation): supported by recorded fund/communication trail {bank_cite}."
                    ));
                }
                lines.push(format!(
                    "- Bharatiya Sakshya Adhiniyam (BSA), 2023 — Section 63 (Admissibility of Electronic Records): applicable for preserving SHA-256 hashes of all original digital evidence files {primary_cite}."
                ));
                lines.push(format!(
                    "- Bharatiya Nagarik Suraksha Sanhita (BNSS), 2023 — Section 94 (Production of Documents/Electronic Records) & TRAI guidelines: applicable for telecom CDR/CAF/IPDR and bank KYC requisitions {primary_cite}."
                ));
                if has_rapid_money {
                    lines.push(format!(
                        "- Prevention of Money Laundering Act (PMLA), 2002 — Sections 3 & 4: consider review if multi-hop rapid layering of proceeds is verified {bank_cite}."
                    ));
                }
                lines.push(String::new());
                lines.push(MANDATORY_LEGAL_ADVISORY_DISCLAIMER.to_string());
            }
            SupportedLanguage::Ta => {
                lines.push(format!(
                    "வழக்கு {} ஆதாரங்களின் அடிப்படையில் பொருந்தக்கூடிய சட்டப் பிரிவுகள்:",
                    ctx.case_meta.crime_number
                ));
                if has_telecom || has_bank {
                    lines.push(format!(
                        "- தகவல் தொழில்நுட்பச் சட்டம், 2000 (IT Act) — பிரிவு 66C (அடையாளத் திருட்டு) & பிரிவு 66D (கணினி வளம் மூலம் ஆள்மாறாட்ட மோசடி): தொலைத்தொடர்பு மற்றும் பணப் பரிமாற்ற பதிவுகளின் அடிப்படையில் {primary_cite}."
                    ));
                    lines.push(format!(
                        "- பாரதிய நியாய சன்ஹிதா (BNS), 2023 — பிரிவு 318 (மோசடி / முந்தைய IPC 420) & பிரிவு 319 (ஆள்மாறாட்ட மோசடி): வங்கி/அழைப்பு பதிவுகளின் அடிப்படையில் {bank_cite}."
                    ));
                }
                lines.push(format!(
                    "- பாரதிய சாக்ஷிய அதிநியம் (BSA), 2023 — பிரிவு 63 (மின்னணு ஆதாரங்களின் ஏற்புடைமை): SHA-256 ஹாஷ் மூலம் பாதுகாக்கப்பட்ட மூல ஆவணங்களுக்குப் பொருந்தும் {primary_cite}."
                ));
                lines.push(format!(
                    "- பாரதிய நாகரிக் சுரக்ஷா சன்ஹிதா (BNSS), 2023 — பிரிவு 94: தொலைத்தொடர்பு நிறுவனங்கள் மற்றும் வங்கிகளிடம் CDR/CAF/KYC கோருவதற்குப் பொருந்தும் {primary_cite}."
                ));
                lines.push(String::new());
                lines.push(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA.to_string());
            }
            SupportedLanguage::TaEn => {
                lines.push(format!(
                    "Case {} evidence அடிப்படையில் applicable legal provisions:",
                    ctx.case_meta.crime_number
                ));
                if has_telecom || has_bank {
                    lines.push(format!(
                        "- IT Act 2000 — Section 66C & Section 66D (digital impersonation / cheating) {primary_cite}."
                    ));
                    lines.push(format!(
                        "- BNS 2023 — Section 318 (Cheating / erstwhile IPC 420) & Section 319 {bank_cite}."
                    ));
                }
                lines.push(format!(
                    "- BSA 2023 — Section 63 (electronic evidence SHA-256 certificate) & BNSS 2023 — Section 94 (telecom/bank requisition) {primary_cite}."
                ));
                lines.push(String::new());
                lines.push(MANDATORY_LEGAL_ADVISORY_DISCLAIMER.to_string());
                lines.push(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA.to_string());
            }
        }

        let tc = LlmToolCallRecord {
            tool_name: "get_case_summary".into(),
            arguments: json!({}),
            result_row_count: citations.len(),
            execution_ms: started.elapsed().as_millis() as u64,
        };

        Self::build_response(lang, lines.join("\n"), citations, vec![tc], true, false)
    }

    fn handle_next_steps(req: &LlmRequest, started: Instant) -> LlmResponse {
        let ctx = &req.evidence_context;
        let lang = req.detected_language;
        let mut citations = Vec::new();
        let mut steps = Vec::new();

        // 1. Identify frequent contacts in CDR missing CAF records
        let caf_phones: HashSet<&str> = ctx
            .caf_records
            .iter()
            .map(|c| c.phone_number.as_str())
            .collect();
        let mut contact_counts: BTreeMap<&str, Vec<&CdrRecord>> = BTreeMap::new();
        for r in &ctx.cdr_records {
            contact_counts
                .entry(r.called_number.as_str())
                .or_default()
                .push(r);
            contact_counts
                .entry(r.calling_number.as_str())
                .or_default()
                .push(r);
        }
        let mut missing_caf_contacts: Vec<(&str, usize, &CdrRecord)> = contact_counts
            .into_iter()
            .filter(|(num, _)| !caf_phones.contains(num))
            .filter_map(|(num, recs)| recs.first().map(|r| (num, recs.len(), *r)))
            .collect();
        missing_caf_contacts.sort_by(|a, b| b.1.cmp(&a.1));

        if let Some((phone, count, sample)) = missing_caf_contacts.first() {
            let cit = Self::cdr_citation(ctx, sample);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            let op = sample.operator.as_deref().unwrap_or("the telecom operator");
            citations.push(cit);
            steps.push(match lang {
                SupportedLanguage::En => format!(
                    "1. Obtain CAF/KYC for frequent contact {phone} ({count} CDR entries, operator: {op}) — no CAF record is currently in this case {tag}."
                ),
                SupportedLanguage::Ta => format!(
                    "1. {phone} என்ற எண்ணிற்கு CAF/KYC விவரங்களைப் பெறவும் ({count} அழைப்புப் பதிவுகள், நிறுவனம்: {op}) — இந்த வழக்கில் இன்னும் CAF பதிவு இல்லை {tag}."
                ),
                SupportedLanguage::TaEn => format!(
                    "1. Frequent contact {phone} ({count} CDR entries, {op})-க்கு CAF/KYC request அனுப்பவும் — தற்போது case-ல் CAF இல்லை {tag}."
                ),
            });
        }

        // 2. Identify bank recipient / counterparty to trace
        if let Some(bank) = ctx
            .bank_transactions
            .iter()
            .find(|b| b.debit_amount.unwrap_or(0.0) > 0.0)
            .or_else(|| ctx.bank_transactions.first())
        {
            let cit = Self::bank_citation(ctx, bank);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            let cp = bank
                .counterparty
                .as_deref()
                .unwrap_or(bank.narration.as_str());
            let amt = bank.debit_amount.or(bank.credit_amount).unwrap_or(0.0);
            citations.push(cit);
            steps.push(match lang {
                SupportedLanguage::En => format!(
                    "2. Issue a KYC & account-freeze inquiry to the recipient bank nodal officer for counterparty \"{cp}\" (INR {amt:.2}, ref: {}) {tag}.",
                    bank.reference_number.as_deref().unwrap_or("N/A")
                ),
                SupportedLanguage::Ta => format!(
                    "2. \"{cp}\" (ரூ. {amt:.2}, ref: {}) பரிமாற்றத்திற்கான பெறுநர் வங்கியின் நோடல் அதிகாரிக்கு KYC மற்றும் கணக்கு முடக்கக் கோரிக்கை அனுப்பவும் {tag}.",
                    bank.reference_number.as_deref().unwrap_or("N/A")
                ),
                SupportedLanguage::TaEn => format!(
                    "2. Counterparty \"{cp}\" (INR {amt:.2}, ref: {})-க்கு recipient bank nodal officer-க்கு KYC & freeze email draft அனுப்பவும் {tag}.",
                    bank.reference_number.as_deref().unwrap_or("N/A")
                ),
            });
        }

        // 3. Identify unparsed / NEEDS_OCR evidence files
        if let Some(unparsed) = ctx.evidence_files.iter().find(|f| {
            matches!(
                f.status,
                EvidenceFileStatus::Ready
                    | EvidenceFileStatus::NeedsOcr
                    | EvidenceFileStatus::Error
            )
        }) {
            let cit = SourceCitation {
                citation_id: format!("file:{}", unparsed.id),
                case_id: unparsed.case_id,
                crime_number: ctx.case_meta.crime_number.clone(),
                evidence_file_id: unparsed.id,
                file_name: unparsed.file_name.clone(),
                sha256_hash: unparsed.sha256_hash.clone(),
                record_type: unparsed.confirmed_record_type,
                record_table: "evidence_files".into(),
                record_id: 0,
                location: "File Inventory".into(),
                snippet: format!("Status: {:?}", unparsed.status),
                is_cross_case: false,
                is_ocr_extract: None,
                ocr_confidence: None,
            };
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            steps.push(match lang {
                SupportedLanguage::En => format!(
                    "3. Process pending evidence file \"{}\" (current status: {:?}) so its records enter structured analysis {tag}.",
                    unparsed.file_name, unparsed.status
                ),
                SupportedLanguage::Ta => format!(
                    "3. நிலுவையில் உள்ள ஆதாரக் கோப்பு \"{}\" (நிலை: {:?}) பகுப்பாய்விற்காக செயலாக்கவும் {tag}.",
                    unparsed.file_name, unparsed.status
                ),
                SupportedLanguage::TaEn => format!(
                    "3. Pending evidence file \"{}\" (status: {:?})-ஐ parse/OCR செய்து analysis-ல் சேர்க்கவும் {tag}.",
                    unparsed.file_name, unparsed.status
                ),
            });
        }

        // 4. Cross-case links
        if let Some(m) = ctx.cross_case_matches.first() {
            citations.push(m.source_citation.clone());
            citations.push(m.matched_citation.clone());
            steps.push(match lang {
                SupportedLanguage::En => format!(
                    "4. Coordinate on shared {} indicator \"{}\" linking this case [{}, {}] with linked case {} [{}, {}].",
                    m.indicator_type,
                    m.normalized_value,
                    m.source_citation.file_name,
                    m.source_citation.location,
                    m.matched_crime_number,
                    m.matched_citation.file_name,
                    m.matched_citation.location
                ),
                SupportedLanguage::Ta => format!(
                    "4. பகிரப்பட்ட {} குறியீடு \"{}\" வழியாக இந்த வழக்கு [{}, {}] மற்றும் தொடர்புடைய வழக்கு {} [{}, {}] ஆகியவற்றை ஒருங்கிணைத்து விசாரிக்கவும்.",
                    m.indicator_type,
                    m.normalized_value,
                    m.source_citation.file_name,
                    m.source_citation.location,
                    m.matched_crime_number,
                    m.matched_citation.file_name,
                    m.matched_citation.location
                ),
                SupportedLanguage::TaEn => format!(
                    "4. Shared {} indicator \"{}\" links this case [{}, {}] with {} [{}, {}] — cross-case verification செய்யவும்.",
                    m.indicator_type,
                    m.normalized_value,
                    m.source_citation.file_name,
                    m.source_citation.location,
                    m.matched_crime_number,
                    m.matched_citation.file_name,
                    m.matched_citation.location
                ),
            });
        }

        if steps.is_empty() {
            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "suggest_next_steps".into(),
                    arguments: json!({}),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        let header = match lang {
            SupportedLanguage::En => format!(
                "Recommended Next Investigative Steps for Case {} (based on case records):",
                ctx.case_meta.crime_number
            ),
            SupportedLanguage::Ta => format!(
                "வழக்கு {} -க்கான அடுத்தகட்ட விசாரணை நடவடிக்கைகள் (ஆதாரப் பதிவுகளின் அடிப்படையில்):",
                ctx.case_meta.crime_number
            ),
            SupportedLanguage::TaEn => format!(
                "Case {} -க்கான Recommended Next Investigative Steps (evidence அடிப்படையில்):",
                ctx.case_meta.crime_number
            ),
        };

        let content = format!("{header}\n{}", steps.join("\n"));
        let tc = LlmToolCallRecord {
            tool_name: "suggest_next_steps".into(),
            arguments: json!({}),
            result_row_count: citations.len(),
            execution_ms: started.elapsed().as_millis() as u64,
        };

        Self::build_response(lang, content, citations, vec![tc], false, false)
    }

    fn handle_case_summary(req: &LlmRequest, started: Instant) -> LlmResponse {
        let ctx = &req.evidence_context;
        let lang = req.detected_language;

        if !ctx.has_any_records() {
            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "get_case_summary".into(),
                    arguments: json!({}),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        let mut citations = Vec::new();
        let mut bullets = Vec::new();

        if let Some(cdr) = ctx.cdr_records.first() {
            let cit = Self::cdr_citation(ctx, cdr);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            bullets.push(match lang {
                SupportedLanguage::En => format!(
                    "- CDR Records: {} parsed calls (sample: {} -> {}, {}s) {tag}.",
                    ctx.cdr_records.len(),
                    cdr.calling_number,
                    cdr.called_number,
                    cdr.duration_seconds
                ),
                SupportedLanguage::Ta => format!(
                    "- CDR அழைப்புப் பதிவுகள்: {} பதிவுகள் (மாதிரி: {} -> {}, {} விநாடிகள்) {tag}.",
                    ctx.cdr_records.len(),
                    cdr.calling_number,
                    cdr.called_number,
                    cdr.duration_seconds
                ),
                SupportedLanguage::TaEn => format!(
                    "- CDR Records: {} parsed calls (sample: {} -> {}, {}s) {tag}.",
                    ctx.cdr_records.len(),
                    cdr.calling_number,
                    cdr.called_number,
                    cdr.duration_seconds
                ),
            });
        }

        if let Some(caf) = ctx.caf_records.first() {
            let cit = Self::caf_citation(ctx, caf);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            bullets.push(match lang {
                SupportedLanguage::En => format!(
                    "- CAF Records: {} subscriber records (e.g., {} — {}) {tag}.",
                    ctx.caf_records.len(),
                    caf.phone_number,
                    caf.subscriber_name.as_deref().unwrap_or("Unknown")
                ),
                SupportedLanguage::Ta => format!(
                    "- CAF சந்தாதாரர் பதிவுகள்: {} பதிவுகள் ({} — {}) {tag}.",
                    ctx.caf_records.len(),
                    caf.phone_number,
                    caf.subscriber_name.as_deref().unwrap_or("தெரியவில்லை")
                ),
                SupportedLanguage::TaEn => format!(
                    "- CAF Records: {} records ({} — {}) {tag}.",
                    ctx.caf_records.len(),
                    caf.phone_number,
                    caf.subscriber_name.as_deref().unwrap_or("Unknown")
                ),
            });
        }

        if let Some(ipdr) = ctx.ipdr_records.first() {
            let cit = Self::ipdr_citation(ctx, ipdr);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            bullets.push(format!(
                "- IPDR Sessions: {} records (sample: {} -> {}) {tag}.",
                ctx.ipdr_records.len(),
                ipdr.source_ip,
                ipdr.destination_ip
            ));
        }

        if let Some(bank) = ctx.bank_transactions.first() {
            let cit = Self::bank_citation(ctx, bank);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            let total_debits: f64 = ctx
                .bank_transactions
                .iter()
                .filter_map(|b| b.debit_amount)
                .sum();
            citations.push(cit);
            bullets.push(match lang {
                SupportedLanguage::En => format!(
                    "- Bank Transactions: {} transactions (total debits: INR {:.2}, sample: {}) {tag}.",
                    ctx.bank_transactions.len(),
                    total_debits,
                    bank.narration
                ),
                SupportedLanguage::Ta => format!(
                    "- வங்கிப் பரிமாற்றங்கள்: {} பரிமாற்றங்கள் (மொத்தப் பற்று: ரூ. {:.2}, விவரம்: {}) {tag}.",
                    ctx.bank_transactions.len(),
                    total_debits,
                    bank.narration
                ),
                SupportedLanguage::TaEn => format!(
                    "- Bank Transactions: {} records (total debit: INR {:.2}, narration: {}) {tag}.",
                    ctx.bank_transactions.len(),
                    total_debits,
                    bank.narration
                ),
            });
        }

        if let Some(ocr) = ctx.ocr_extracts.first() {
            let cit = Self::ocr_citation(ctx, ocr);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            bullets.push(format!(
                "- OCR Extracts: {} scanned page(s) processed (confidence {:.0}%) {tag}.",
                ctx.ocr_extracts.len(),
                ocr.confidence_score * 100.0
            ));
        }

        if !ctx.cross_case_matches.is_empty() {
            let m = &ctx.cross_case_matches[0];
            citations.push(m.source_citation.clone());
            bullets.push(format!(
                "- Cross-Case Links (FR-2.4): {} match(es), e.g., {} {} linked with {} [{}, {}].",
                ctx.cross_case_matches.len(),
                m.indicator_type,
                m.normalized_value,
                m.matched_crime_number,
                m.source_citation.file_name,
                m.source_citation.location
            ));
        }

        let header = match lang {
            SupportedLanguage::En => format!(
                "Case Investigation Summary — {} ({}, {}):",
                ctx.case_meta.crime_number, ctx.case_meta.police_station, ctx.case_meta.district
            ),
            SupportedLanguage::Ta => format!(
                "வழக்கு விசாரணை சுருக்கம் — {} ({}, {}):",
                ctx.case_meta.crime_number, ctx.case_meta.police_station, ctx.case_meta.district
            ),
            SupportedLanguage::TaEn => format!(
                "Case Summary / வழக்கு சுருக்கம் — {} ({}, {}):",
                ctx.case_meta.crime_number, ctx.case_meta.police_station, ctx.case_meta.district
            ),
        };

        let content = format!("{header}\n{}", bullets.join("\n"));
        let tc = LlmToolCallRecord {
            tool_name: "get_case_summary".into(),
            arguments: json!({}),
            result_row_count: citations.len(),
            execution_ms: started.elapsed().as_millis() as u64,
        };

        Self::build_response(lang, content, citations, vec![tc], false, false)
    }

    fn handle_phone_lookup(
        req: &LlmRequest,
        phone: &str,
        resolved_from_history: bool,
        last_month_only: bool,
        night_only: bool,
        started: Instant,
    ) -> LlmResponse {
        let ctx = &req.evidence_context;
        let lang = req.detected_language;

        let mut matching_cdrs: Vec<&CdrRecord> = ctx
            .cdr_records
            .iter()
            .filter(|r| r.calling_number == phone || r.called_number == phone)
            .collect();

        // Apply "last month" filter relative to the newest timestamp for this number (or case)
        if last_month_only && !matching_cdrs.is_empty() {
            let max_ts = matching_cdrs
                .iter()
                .map(|r| r.call_timestamp)
                .max()
                .unwrap();
            let (target_year, target_month) = if max_ts.month() == 1 {
                (max_ts.year() - 1, 12)
            } else {
                (max_ts.year(), max_ts.month() - 1)
            };
            matching_cdrs.retain(|r| {
                r.call_timestamp.year() == target_year && r.call_timestamp.month() == target_month
            });
        }

        if night_only {
            matching_cdrs.retain(|r| Self::is_night_ist(r.call_timestamp));
        }

        let matching_cafs: Vec<&CafRecord> = ctx
            .caf_records
            .iter()
            .filter(|r| r.phone_number == phone)
            .collect();

        let matching_ipdrs: Vec<&IpdrRecord> = ctx
            .ipdr_records
            .iter()
            .filter(|r| r.subscriber_number.as_deref() == Some(phone))
            .collect();

        let matching_banks: Vec<&BankTransactionRecord> = ctx
            .bank_transactions
            .iter()
            .filter(|b| {
                b.narration.contains(phone)
                    || b.counterparty.as_deref().unwrap_or("").contains(phone)
            })
            .collect();

        let matching_ocrs: Vec<&OcrExtractSnapshot> = ctx
            .ocr_extracts
            .iter()
            .filter(|o| o.extracted_text.contains(phone))
            .collect();

        let has_any = !matching_cdrs.is_empty()
            || (!last_month_only
                && (!matching_cafs.is_empty()
                    || !matching_ipdrs.is_empty()
                    || !matching_banks.is_empty()
                    || !matching_ocrs.is_empty()));

        if !has_any {
            let refusal = match lang {
                SupportedLanguage::En => format!(
                    "No records were found in Case {} matching phone number {phone}{}. No external or fabricated records can be provided.",
                    ctx.case_meta.crime_number,
                    if last_month_only { " for the previous month" } else if night_only { " during night hours (22:00–05:00 IST)" } else { "" }
                ),
                SupportedLanguage::Ta => format!(
                    "வழக்கு {} ஆதாரப் பதிவுகளில் {phone} என்ற தொலைபேசி எண்ணிற்கான{} பதிவுகள் எதுவும் இல்லை. இல்லாத தரவை உருவாக்க இயலாது.",
                    ctx.case_meta.crime_number,
                    if last_month_only { " கடந்த மாத" } else if night_only { " இரவு நேர (22:00–05:00 IST)" } else { "" }
                ),
                SupportedLanguage::TaEn => format!(
                    "Case {} records-ல் phone number {phone}{} எதுவும் இல்லை. Case evidence-ல் இல்லாத data-ஐ fabricate செய்ய முடியாது.",
                    ctx.case_meta.crime_number,
                    if last_month_only { " (last month)" } else if night_only { " (iravu / night hours)" } else { "" }
                ),
            };
            return Self::build_response(
                lang,
                refusal,
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "query_cdr".into(),
                    arguments: json!({
                        "phoneNumber": phone,
                        "nightOnly": night_only
                    }),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        let mut citations = Vec::new();
        let mut lines = Vec::new();

        let followup_note = if resolved_from_history {
            match lang {
                SupportedLanguage::En => {
                    format!(" (resolved from earlier turn in this case: {phone})")
                }
                SupportedLanguage::Ta => {
                    format!(" (இந்த வழக்கின் முந்தைய உரையாடலில் இருந்து பெறப்பட்ட எண்: {phone})")
                }
                SupportedLanguage::TaEn => {
                    format!(" (same case history-லிருந்து resolved: {phone})")
                }
            }
        } else {
            String::new()
        };

        let scope_label = if last_month_only {
            match lang {
                SupportedLanguage::En => " — Previous Month Activity",
                SupportedLanguage::Ta => " — கடந்த மாத செயல்பாடு",
                SupportedLanguage::TaEn => " — Last Month / கடந்த மாத Activity",
            }
        } else if night_only {
            match lang {
                SupportedLanguage::En => " — Night Activity (22:00–05:00 IST)",
                SupportedLanguage::Ta => " — இரவு நேர அழைப்புகள் (22:00–05:00 IST)",
                SupportedLanguage::TaEn => " — Iravu / Night Calls (22:00–05:00 IST)",
            }
        } else {
            ""
        };

        lines.push(match lang {
            SupportedLanguage::En => {
                format!("Verified Case Records for {phone}{followup_note}{scope_label}:")
            }
            SupportedLanguage::Ta => {
                format!("{phone} எண்ணிற்கான சரிபார்க்கப்பட்ட வழக்குப் பதிவுகள்{followup_note}{scope_label}:")
            }
            SupportedLanguage::TaEn => {
                format!("{phone} -க்கான Verified Case Records{followup_note}{scope_label}:")
            }
        });

        for r in matching_cdrs.iter().take(10) {
            let cit = Self::cdr_citation(ctx, r);
            let tag = format!("[{}, {}]", cit.file_name, cit.location);
            citations.push(cit);
            lines.push(format!(
                "- CDR: {} -> {} on {} ({}, {}s, tower: {}) {tag}",
                r.calling_number,
                r.called_number,
                r.call_timestamp.format("%Y-%m-%d %H:%M UTC"),
                r.call_type,
                r.duration_seconds,
                r.tower_location.as_deref().unwrap_or("N/A")
            ));
        }

        if !last_month_only {
            for caf in matching_cafs.iter().take(3) {
                let cit = Self::caf_citation(ctx, caf);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- CAF: Subscriber {} ({}, Address: {}) {tag}",
                    caf.subscriber_name.as_deref().unwrap_or("Unknown"),
                    caf.operator.as_deref().unwrap_or("Unknown"),
                    caf.address.as_deref().unwrap_or("N/A")
                ));
            }
            for ipdr in matching_ipdrs.iter().take(3) {
                let cit = Self::ipdr_citation(ctx, ipdr);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- IPDR: {} -> {} (Public IP: {}) {tag}",
                    ipdr.source_ip,
                    ipdr.destination_ip,
                    ipdr.public_ip.as_deref().unwrap_or("N/A")
                ));
            }
            for bank in matching_banks.iter().take(3) {
                let cit = Self::bank_citation(ctx, bank);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- Bank: {} ({}, narration: {}) {tag}",
                    bank.txn_date.format("%Y-%m-%d"),
                    bank.mode.as_deref().unwrap_or("OTHER"),
                    bank.narration
                ));
            }
            for ocr in matching_ocrs.iter().take(2) {
                let cit = Self::ocr_citation(ctx, ocr);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- OCR Extract (processed extract (OCR), confidence {:.0}%): {} {tag}",
                    ocr.confidence_score * 100.0,
                    ocr.extracted_text.chars().take(100).collect::<String>()
                ));
            }
        }

        let tool_name = if !matching_cafs.is_empty() && !last_month_only && !night_only {
            "get_suspect_profile"
        } else {
            "query_cdr"
        };
        let tc = LlmToolCallRecord {
            tool_name: tool_name.into(),
            arguments: json!({
                "phoneNumber": phone,
                "nightOnly": night_only
            }),
            result_row_count: citations.len(),
            execution_ms: started.elapsed().as_millis() as u64,
        };

        Self::build_response(lang, lines.join("\n"), citations, vec![tc], false, false)
    }

    fn synthesize(&self, req: &LlmRequest) -> LlmResponse {
        let started = Instant::now();
        let ctx = &req.evidence_context;
        let lang = req.detected_language;
        let lower = req.user_message.to_ascii_lowercase();

        // 1. Document generation handoff from chat
        if Self::is_document_request(&lower, &req.user_message) {
            return Self::handle_document_request(req, started);
        }

        // 2. Explicit legal advisory request (FR-10.1, FR-10.2)
        if is_legal_advice_requested(&req.user_message) {
            return Self::handle_legal_advisory(req, started);
        }

        // 3. "What next?" investigative lead suggestions (FR-9.1, FR-9.2)
        if Self::is_next_steps_query(&lower, &req.user_message) {
            return Self::handle_next_steps(req, started);
        }

        // 4. Case summary (FR-9.3)
        if Self::is_case_summary_query(&lower, &req.user_message) {
            return Self::handle_case_summary(req, started);
        }

        // 5. Cross-case links query (FR-2.4)
        if Self::is_cross_case_query(&lower, &req.user_message) {
            if ctx.cross_case_matches.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "get_cross_case_links".into(),
                        arguments: json!({}),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }
            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => format!(
                    "Cross-Case Linked Indicators (FR-2.4) for Case {}:",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::Ta => format!(
                    "வழக்கு {} -க்கான பிற வழக்குத் தொடர்புகள் (FR-2.4):",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::TaEn => format!(
                    "Case {} -க்கான Cross-Case Linked Indicators (FR-2.4):",
                    ctx.case_meta.crime_number
                ),
            }];
            for m in &ctx.cross_case_matches {
                citations.push(m.source_citation.clone());
                citations.push(m.matched_citation.clone());
                lines.push(format!(
                    "- {} = {} links {} [{}, {}] with {} [{}, {}]",
                    m.indicator_type,
                    m.normalized_value,
                    m.source_crime_number,
                    m.source_citation.file_name,
                    m.source_citation.location,
                    m.matched_crime_number,
                    m.matched_citation.file_name,
                    m.matched_citation.location
                ));
            }
            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "get_cross_case_links".into(),
                    arguments: json!({}),
                    result_row_count: ctx.cross_case_matches.len(),
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 6. Specific phone number lookup (explicit or resolved from case history follow-up)
        let explicit_phones = Self::extract_phones(&req.user_message);
        let wants_last_month = Self::wants_last_month(&lower, &req.user_message);
        let wants_night = Self::wants_night_calls(&lower, &req.user_message);

        if let Some(phone) = explicit_phones.first() {
            return Self::handle_phone_lookup(
                req,
                phone,
                false,
                wants_last_month,
                wants_night,
                started,
            );
        }

        if Self::is_followup_query(&lower, &req.user_message) {
            if let Some(prev_phone) = Self::resolve_phone_from_case_history(req) {
                return Self::handle_phone_lookup(
                    req,
                    &prev_phone,
                    true,
                    wants_last_month,
                    wants_night,
                    started,
                );
            }
            // No prior phone in THIS case's history -> refuse without leaking any other case!
            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "query_cdr".into(),
                    arguments: json!({}),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        // 7. Specific IP lookup
        if let Some(ip) = Self::extract_ips(&req.user_message).first() {
            let matches: Vec<&IpdrRecord> = ctx
                .ipdr_records
                .iter()
                .filter(|r| {
                    r.source_ip == *ip
                        || r.destination_ip == *ip
                        || r.public_ip.as_deref() == Some(ip.as_str())
                })
                .collect();
            if matches.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "query_ipdr".into(),
                        arguments: json!({ "ipFilter": ip }),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }
            let mut citations = Vec::new();
            let mut lines = vec![format!("Verified IPDR Sessions matching {ip}:")];
            for r in matches.iter().take(10) {
                let cit = Self::ipdr_citation(ctx, r);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- {} -> {} (Public IP: {}, Subscriber: {}) {tag}",
                    r.source_ip,
                    r.destination_ip,
                    r.public_ip.as_deref().unwrap_or("N/A"),
                    r.subscriber_number.as_deref().unwrap_or("N/A")
                ));
            }
            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "query_ipdr".into(),
                    arguments: json!({ "ipFilter": ip }),
                    result_row_count: matches.len(),
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 8. Specific Bank Account / Bank Transfer lookup
        let explicit_accounts = Self::extract_accounts(&req.user_message);
        let mentions_bank = !explicit_accounts.is_empty()
            || lower.contains("bank")
            || lower.contains("transaction")
            || lower.contains("transfer")
            || lower.contains("upi")
            || lower.contains("imps")
            || lower.contains("neft")
            || lower.contains("panam")
            || lower.contains("vanki")
            || req.user_message.contains("வங்கி")
            || req.user_message.contains("பணம்")
            || req.user_message.contains("பரிமாற்றம்");

        if mentions_bank {
            let mut matches: Vec<&BankTransactionRecord> =
                if let Some(acct) = explicit_accounts.first() {
                    ctx.bank_transactions
                        .iter()
                        .filter(|b| {
                            b.account_number.as_deref() == Some(acct.as_str())
                                || b.narration.contains(acct.as_str())
                        })
                        .collect()
                } else if let Some(org) = Self::detect_target_org(&lower) {
                    let org_key = org
                        .split_whitespace()
                        .next()
                        .unwrap_or(&org)
                        .to_ascii_lowercase();
                    ctx.bank_transactions
                        .iter()
                        .filter(|b| {
                            b.bank_name
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&org_key)
                                || b.narration.to_ascii_lowercase().contains(&org_key)
                                || b.counterparty
                                    .as_deref()
                                    .unwrap_or("")
                                    .to_ascii_lowercase()
                                    .contains(&org_key)
                        })
                        .collect()
                } else {
                    ctx.bank_transactions.iter().collect()
                };

            if matches.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "query_bank".into(),
                        arguments: json!({ "query": req.user_message }),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }

            matches.truncate(10);
            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => format!(
                    "Verified Bank Transactions in Case {}:",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::Ta => format!(
                    "வழக்கு {} -இல் சரிபார்க்கப்பட்ட வங்கிப் பரிமாற்றங்கள்:",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::TaEn => format!(
                    "Case {} -ல் உள்ள Verified Bank Transactions (பணப் பரிமாற்றங்கள்):",
                    ctx.case_meta.crime_number
                ),
            }];
            for b in &matches {
                let cit = Self::bank_citation(ctx, b);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                let amt = if let Some(d) = b.debit_amount {
                    format!("Debit INR {:.2}", d)
                } else if let Some(c) = b.credit_amount {
                    format!("Credit INR {:.2}", c)
                } else {
                    "INR 0.00".into()
                };
                lines.push(format!(
                    "- {} | {} | {} | Counterparty: {} | {} {tag}",
                    b.txn_date.format("%Y-%m-%d %H:%M UTC"),
                    amt,
                    b.mode.as_deref().unwrap_or("OTHER"),
                    b.counterparty.as_deref().unwrap_or("N/A"),
                    b.narration
                ));
            }

            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "query_bank".into(),
                    arguments: json!({}),
                    result_row_count: matches.len(),
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 9. OCR extract queries
        if lower.contains("ocr") || lower.contains("scan") || req.user_message.contains("ஸ்கேன்")
        {
            if ctx.ocr_extracts.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![],
                    false,
                    true,
                );
            }
            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => "OCR Processed Extracts in Active Case:".to_string(),
                SupportedLanguage::Ta => "வழக்கில் உள்ள OCR செயலாக்கப்பட்ட பதிவுகள்:".to_string(),
                SupportedLanguage::TaEn => "Active case-ல் உள்ள OCR Processed Extracts:".to_string(),
            }];
            for o in ctx.ocr_extracts.iter().take(5) {
                let cit = Self::ocr_citation(ctx, o);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- {} (confidence {:.0}%): {} {tag}",
                    o.label,
                    o.confidence_score * 100.0,
                    o.extracted_text.chars().take(160).collect::<String>()
                ));
            }
            return Self::build_response(lang, lines.join("\n"), citations, vec![], false, false);
        }

        // 10. Night calls or Pattern detection queries
        if wants_night || Self::is_pattern_query(&lower, &req.user_message) {
            let night_cdrs: Vec<&CdrRecord> = ctx
                .cdr_records
                .iter()
                .filter(|r| Self::is_night_ist(r.call_timestamp))
                .collect();

            if wants_night && !night_cdrs.is_empty() {
                let mut citations = Vec::new();
                let mut lines = vec![match lang {
                    SupportedLanguage::En => "Night-Time CDR Activity (22:00–05:00 IST) — Investigative Indicators for IO Verification:".to_string(),
                    SupportedLanguage::Ta => "இரவு நேர அழைப்புப் பதிவுகள் (22:00–05:00 IST) — விசாரணை அதிகாரியின் சரிபார்ப்புக்கான குறியீடுகள்:".to_string(),
                    SupportedLanguage::TaEn => "Iravu / Night Calls (22:00–05:00 IST) — IO verification-க்கான investigative indicators:".to_string(),
                }];
                for r in night_cdrs.iter().take(10) {
                    let cit = Self::cdr_citation(ctx, r);
                    let tag = format!("[{}, {}]", cit.file_name, cit.location);
                    citations.push(cit);
                    lines.push(format!(
                        "- {} -> {} at {} ({}, {}s) {tag}",
                        r.calling_number,
                        r.called_number,
                        r.call_timestamp.format("%Y-%m-%d %H:%M UTC"),
                        r.call_type,
                        r.duration_seconds
                    ));
                }
                return Self::build_response(
                    lang,
                    lines.join("\n"),
                    citations,
                    vec![LlmToolCallRecord {
                        tool_name: "query_cdr".into(),
                        arguments: json!({ "nightOnly": true }),
                        result_row_count: night_cdrs.len(),
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    false,
                );
            }

            if !ctx.pattern_indicators.is_empty() {
                let mut citations = Vec::new();
                let mut lines = vec![match lang {
                    SupportedLanguage::En => "Detected Pattern Indicators (for IO verification only, not conclusions of guilt):".to_string(),
                    SupportedLanguage::Ta => "கண்டறியப்பட்ட முறைமைக் குறியீடுகள் (விசாரணை அதிகாரியின் சரிபார்ப்புக்கு மட்டுமே):".to_string(),
                    SupportedLanguage::TaEn => "Detected Pattern Indicators (IO verification-க்கான indicators மட்டுமே):".to_string(),
                }];
                for p in ctx.pattern_indicators.iter().take(8) {
                    let tag = p
                        .citations
                        .first()
                        .map(|c| format!(" [{}, {}]", c.file_name, c.location))
                        .unwrap_or_default();
                    for c in &p.citations {
                        citations.push(c.clone());
                    }
                    let title = if lang == SupportedLanguage::Ta {
                        &p.title_ta
                    } else {
                        &p.title
                    };
                    let desc = if lang == SupportedLanguage::Ta {
                        &p.description_ta
                    } else {
                        &p.description
                    };
                    lines.push(format!("- [{}] {}: {}{tag}", p.severity, title, desc));
                }
                return Self::build_response(
                    lang,
                    lines.join("\n"),
                    citations,
                    vec![LlmToolCallRecord {
                        tool_name: "detect_patterns".into(),
                        arguments: json!({}),
                        result_row_count: ctx.pattern_indicators.len(),
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    false,
                );
            }

            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![LlmToolCallRecord {
                    tool_name: "detect_patterns".into(),
                    arguments: json!({}),
                    result_row_count: 0,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                true,
            );
        }

        // 11. Top contacts query
        if Self::is_top_contacts_query(&lower, &req.user_message) {
            if ctx.cdr_records.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "get_top_contacts".into(),
                        arguments: json!({}),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }
            let mut counts: HashMap<&str, (usize, i64, &CdrRecord)> = HashMap::new();
            for r in &ctx.cdr_records {
                let entry = counts.entry(r.called_number.as_str()).or_insert((0, 0, r));
                entry.0 += 1;
                entry.1 += r.duration_seconds as i64;
            }
            let mut ranked: Vec<(&str, usize, i64, &CdrRecord)> = counts
                .into_iter()
                .map(|(k, (c, d, r))| (k, c, d, r))
                .collect();
            ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));

            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => "Top Contacted Numbers in Active Case CDR:".to_string(),
                SupportedLanguage::Ta => {
                    "வழக்கு CDR பதிவுகளில் அதிகம் தொடர்பு கொள்ளப்பட்ட எண்கள்:".to_string()
                }
                SupportedLanguage::TaEn => {
                    "Active case CDR-ல் உள்ள Top Contacted Numbers:".to_string()
                }
            }];
            for (num, cnt, dur, sample) in ranked.iter().take(5) {
                let cit = Self::cdr_citation(ctx, sample);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!("- {num}: {cnt} call(s), total {dur}s {tag}"));
            }
            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "get_top_contacts".into(),
                    arguments: json!({ "limit": 5 }),
                    result_row_count: ranked.len().min(5),
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 12. CAF / subscriber name search
        if lower.contains("caf")
            || lower.contains("subscriber")
            || lower.contains("who owns")
            || lower.contains("yaaru")
            || req.user_message.contains("சந்தாதாரர்")
            || req.user_message.contains("யாரு")
        {
            if ctx.caf_records.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "query_caf".into(),
                        arguments: json!({ "query": req.user_message }),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }
            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => "Verified CAF Subscriber Records:".to_string(),
                SupportedLanguage::Ta => "சரிபார்க்கப்பட்ட CAF சந்தாதாரர் பதிவுகள்:".to_string(),
                SupportedLanguage::TaEn => "Verified CAF Subscriber Records:".to_string(),
            }];
            for caf in ctx.caf_records.iter().take(5) {
                let cit = Self::caf_citation(ctx, caf);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- {} -> {} (Operator: {}, Address: {}) {tag}",
                    caf.phone_number,
                    caf.subscriber_name.as_deref().unwrap_or("Unknown"),
                    caf.operator.as_deref().unwrap_or("Unknown"),
                    caf.address.as_deref().unwrap_or("N/A")
                ));
            }
            let row_count = citations.len();
            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "query_caf".into(),
                    arguments: json!({}),
                    result_row_count: row_count,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 13. General CDR query
        if lower.contains("cdr")
            || lower.contains("call")
            || req.user_message.contains("அழைப்பு")
            || lower.contains("azhaippu")
        {
            if ctx.cdr_records.is_empty() {
                return Self::build_response(
                    lang,
                    localized_ungrounded_refusal(lang),
                    vec![],
                    vec![LlmToolCallRecord {
                        tool_name: "query_cdr".into(),
                        arguments: json!({}),
                        result_row_count: 0,
                        execution_ms: started.elapsed().as_millis() as u64,
                    }],
                    false,
                    true,
                );
            }
            let mut citations = Vec::new();
            let mut lines = vec![match lang {
                SupportedLanguage::En => format!(
                    "Verified CDR Records for Case {}:",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::Ta => format!(
                    "வழக்கு {} -இன் சரிபார்க்கப்பட்ட CDR அழைப்புப் பதிவுகள்:",
                    ctx.case_meta.crime_number
                ),
                SupportedLanguage::TaEn => {
                    format!("Case {} -ன் Verified CDR Calls:", ctx.case_meta.crime_number)
                }
            }];
            for r in ctx.cdr_records.iter().take(8) {
                let cit = Self::cdr_citation(ctx, r);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                citations.push(cit);
                lines.push(format!(
                    "- {} -> {} on {} ({}, {}s) {tag}",
                    r.calling_number,
                    r.called_number,
                    r.call_timestamp.format("%Y-%m-%d %H:%M UTC"),
                    r.call_type,
                    r.duration_seconds
                ));
            }
            let row_count = citations.len();
            return Self::build_response(
                lang,
                lines.join("\n"),
                citations,
                vec![LlmToolCallRecord {
                    tool_name: "query_cdr".into(),
                    arguments: json!({}),
                    result_row_count: row_count,
                    execution_ms: started.elapsed().as_millis() as u64,
                }],
                false,
                false,
            );
        }

        // 14. Keyword search across subscriber names / bank narrations / OCR text; else strict refusal (FR-7.4)
        let mut matched_citations = Vec::new();
        let mut matched_lines = Vec::new();
        let query_terms: Vec<String> = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 4)
            .map(|w| w.to_string())
            .collect();

        for caf in &ctx.caf_records {
            let name = caf
                .subscriber_name
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !name.is_empty() && query_terms.iter().any(|t| name.contains(t)) {
                let cit = Self::caf_citation(ctx, caf);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                matched_citations.push(cit);
                matched_lines.push(format!(
                    "- CAF match: {} ({}) {tag}",
                    caf.subscriber_name.as_deref().unwrap_or("Unknown"),
                    caf.phone_number
                ));
            }
        }
        for bank in &ctx.bank_transactions {
            let hay = format!(
                "{} {} {}",
                bank.narration,
                bank.counterparty.as_deref().unwrap_or(""),
                bank.bank_name.as_deref().unwrap_or("")
            )
            .to_ascii_lowercase();
            if query_terms.iter().any(|t| hay.contains(t)) {
                let cit = Self::bank_citation(ctx, bank);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                matched_citations.push(cit);
                matched_lines.push(format!(
                    "- Bank match: {} ({}) {tag}",
                    bank.narration,
                    bank.txn_date.format("%Y-%m-%d")
                ));
            }
        }
        for ocr in &ctx.ocr_extracts {
            let hay = ocr.extracted_text.to_ascii_lowercase();
            if query_terms.iter().any(|t| hay.contains(t)) {
                let cit = Self::ocr_citation(ctx, ocr);
                let tag = format!("[{}, {}]", cit.file_name, cit.location);
                matched_citations.push(cit);
                matched_lines.push(format!(
                    "- OCR match: {} {tag}",
                    ocr.extracted_text.chars().take(120).collect::<String>()
                ));
            }
        }

        if matched_citations.is_empty() {
            return Self::build_response(
                lang,
                localized_ungrounded_refusal(lang),
                vec![],
                vec![],
                false,
                true,
            );
        }

        Self::build_response(
            lang,
            matched_lines.join("\n"),
            matched_citations,
            vec![],
            false,
            false,
        )
    }
}

#[async_trait]
impl LlmService for MockLlmProvider {
    fn provider_info(&self) -> LlmProviderMetadata {
        LlmProviderMetadata {
            model_name: MOCK_MODEL_NAME.to_string(),
            version: MOCK_MODEL_VERSION.to_string(),
            provider: LlmProviderKind::Mock,
            license: MOCK_MODEL_LICENSE.to_string(),
            sha256_hash: Self::deterministic_sha256(),
            endpoint_url: "local://mock-deterministic".to_string(),
            num_ctx: 4096,
            supports_tools: true,
            supports_think_disable: false,
        }
    }

    async fn generate(&self, req: LlmRequest) -> AppResult<LlmResponse> {
        let raw = self.synthesize(&req);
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
        let resp = self.generate(req).await?;
        for line in resp.content.split_inclusive('\n') {
            on_chunk(line.to_string());
        }
        Ok(resp)
    }
}
