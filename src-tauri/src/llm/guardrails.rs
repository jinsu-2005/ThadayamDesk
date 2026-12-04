//! Post-generation deterministic guardrails enforcing:
//! - FR-10.1: No unprompted legal provisions
//! - FR-10.2: Mandatory Legal Cell advisory disclaimer on legal responses
//! - FR-7.3 & FR-15.4: Validated source citations grounded in retrieved case context
//! - FR-7.4: Explicit refusal instead of ungrounded/hallucinated factual answers
//! - FR-6.5: Explicit OCR extract disclosure with confidence score
//! - FR-8.6: Pattern findings framed strictly as indicators for IO verification (never guilt)

use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashSet;
use uuid::Uuid;

use crate::contracts::{
    MANDATORY_LEGAL_ADVISORY_DISCLAIMER, MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
};
use crate::llm::language::SupportedLanguage;
use crate::llm::service::{CaseEvidenceContext, LlmResponse};

/// Matches explicit Investigating Officer requests for legal provisions / statutory sections.
static LEGAL_REQUEST_EN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(legal|section|sections|statute|statutes|provision|provisions|ipc|bns|bnss|bsa|pmla|trai|crpc|penal|66c|66d|offen[cs]e|offen[cs]es|it\s+act|evidence\s+act|applicable\s+law|applicable\s+laws|fir\s+section|fir\s+sections|sattam|satta|pirivu|pirivugal)\b",
    )
    .expect("valid legal request regex")
});

/// Matches unprompted statutory citations in model output when legal advice was NOT requested.
static UNPROMPTED_LEGAL_OUTPUT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(\b(IPC|BNS|BNSS|BSA\s*2023|BSA|IT\s+Act|PMLA|TRAI|CrPC|Section\s+\d+[A-Za-z]?|Sec\.?\s*\d+[A-Za-z]?|66C|66D)\b|சட்டப்\s*பிரிவு|பிரிவு\s*\d+|Advisory only — subject to verification by the Legal Cell|ஆலோசனை மட்டுமே — சட்டப் பிரிவின்)",
    )
    .expect("valid unprompted legal output regex")
});

/// Matches guilt-asserting language prohibited by FR-8.6.
static GUILT_ASSERTION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(is\s+guilty|are\s+guilty|proves\s+guilt|conclusively\s+proves|confirmed\s+criminal|definitely\s+committed\s+the\s+crime|guilty\s+of)\b",
    )
    .expect("valid guilt assertion regex")
});

/// Returns `true` ONLY when the IO explicitly requests legal sections, acts, or statutory provisions.
pub fn is_legal_advice_requested(user_query: &str) -> bool {
    if LEGAL_REQUEST_EN_RE.is_match(user_query) {
        return true;
    }
    // Tamil Unicode statutory terms
    let tamil_legal_terms = [
        "சட்டம்",
        "சட்டப்",
        "சட்ட",
        "பிரிவு",
        "பிரிவுகள்",
        "குற்றப் பிரிவு",
        "தண்டனை",
    ];
    tamil_legal_terms.iter().any(|t| user_query.contains(t))
}

/// Builds an explicit localized refusal message when no verified case evidence exists (FR-7.4).
pub fn localized_ungrounded_refusal(language: SupportedLanguage) -> String {
    match language {
        SupportedLanguage::En => {
            "The uploaded case records do not contain verified evidence matching this query. No records, phone numbers, names, or dates can be inferred or fabricated outside the active case files."
                .to_string()
        }
        SupportedLanguage::Ta => {
            "இந்தக் கேள்விக்குப் பொருந்தும் சரிபார்க்கப்பட்ட ஆதாரப் பதிவுகள் தற்போதைய வழக்கு கோப்புகளில் இல்லை. வழக்கு ஆதாரங்களுக்கு வெளியே எந்தத் தரவையும் உருவாக்க இயலாது."
                .to_string()
        }
        SupportedLanguage::TaEn => {
            "Active case records-ல் இந்தக் கேள்விக்குப் பொருந்தும் verified evidence எதுவும் இல்லை. Case files-ல் இல்லாத phone numbers, names, அல்லது dates-ஐ fabricate செய்ய முடியாது."
                .to_string()
        }
    }
}

/// Builds the FR-6.5 OCR extract disclosure banner.
fn build_ocr_notice(language: SupportedLanguage, confidence: f32) -> String {
    let pct = (confidence * 100.0).round();
    match language {
        SupportedLanguage::En => format!(
            "Note (FR-6.5): One or more cited items come from a processed extract (OCR) (confidence: {:.0}% / {:.2}). Verify against the original unaltered scan.",
            pct, confidence
        ),
        SupportedLanguage::Ta => format!(
            "குறிப்பு (FR-6.5): மேற்கோள் காட்டப்பட்ட தகவல்கள் processed extract (OCR) மூலம் பெறப்பட்டவை (நம்பகத்தன்மை: {:.0}% / {:.2}). மூல ஆவணத்துடன் சரிபார்க்கவும்.",
            pct, confidence
        ),
        SupportedLanguage::TaEn => format!(
            "Note (FR-6.5): Cited record(s) processed extract (OCR) மூலமாக எடுக்கப்பட்டவை (confidence: {:.0}% / {:.2}). Original scan-உடன் verify செய்யவும்.",
            pct, confidence
        ),
    }
}

/// Builds the FR-8.6 indicator-not-guilt disclaimer.
fn build_indicator_disclaimer(language: SupportedLanguage) -> &'static str {
    match language {
        SupportedLanguage::En => {
            "Indicator Notice (FR-8.6): Pattern findings are investigative indicators for IO verification only, not conclusions of guilt."
        }
        SupportedLanguage::Ta => {
            "குறியீட்டு அறிவிப்பு (FR-8.6): இந்த முறைமைக் கண்டுபிடிப்புகள் விசாரணை அதிகாரியின் (IO) சரிபார்ப்புக்கான குறியீடுகள் மட்டுமே; குற்றத் தீர்மானம் அல்ல."
        }
        SupportedLanguage::TaEn => {
            "Indicator Notice (FR-8.6): இந்த pattern findings IO verification-க்கான investigative indicators மட்டுமே; guilt conclusion அல்ல."
        }
    }
}

/// Collects all valid evidence file IDs present in the active case context (plus valid cross-case citations).
fn collect_valid_evidence_file_ids(ctx: &CaseEvidenceContext) -> HashSet<Uuid> {
    let mut ids = HashSet::new();
    for f in &ctx.evidence_files {
        ids.insert(f.id);
    }
    for &id in ctx.file_hashes.keys() {
        ids.insert(id);
    }
    for r in &ctx.cdr_records {
        ids.insert(r.evidence_file_id);
    }
    for r in &ctx.ipdr_records {
        ids.insert(r.evidence_file_id);
    }
    for r in &ctx.caf_records {
        ids.insert(r.evidence_file_id);
    }
    for r in &ctx.bank_transactions {
        ids.insert(r.evidence_file_id);
    }
    for r in &ctx.ocr_extracts {
        ids.insert(r.evidence_file_id);
    }
    for m in &ctx.cross_case_matches {
        ids.insert(m.source_citation.evidence_file_id);
        ids.insert(m.matched_citation.evidence_file_id);
    }
    for p in &ctx.pattern_indicators {
        for c in &p.citations {
            ids.insert(c.evidence_file_id);
        }
    }
    ids
}

/// Deterministic post-generation validator & guardrail enforcer.
pub fn validate_and_enforce_guardrails(
    user_query: &str,
    mut response: LlmResponse,
    ctx: &CaseEvidenceContext,
) -> LlmResponse {
    let legal_requested = is_legal_advice_requested(user_query);

    // 1. Validate citations strictly against retrieved evidence context (FR-7.3, FR-15.4)
    let valid_file_ids = collect_valid_evidence_file_ids(ctx);
    response
        .citations
        .retain(|c| valid_file_ids.contains(&c.evidence_file_id) && !c.file_name.trim().is_empty());

    // Check if this is a structured document-generation handoff (allowed without evidence citations)
    let is_doc_request = response
        .tool_calls
        .iter()
        .any(|tc| tc.tool_name == "prepare_document_request");

    // 2. Unprompted legal advice filter (FR-10.1 & FR-10.2)
    if !legal_requested {
        response.is_legal_advisory = false;
        let filtered_lines: Vec<&str> = response
            .content
            .lines()
            .filter(|line| !UNPROMPTED_LEGAL_OUTPUT_RE.is_match(line))
            .collect();
        response.content = filtered_lines.join("\n").trim().to_string();
    } else if !response.is_refusal {
        response.is_legal_advisory = true;
    }

    // 3. Enforce explicit refusal if factual claim lacks verified evidence citations (FR-7.4, FR-15.4)
    if !response.is_refusal && !is_doc_request && response.citations.is_empty() {
        response.is_refusal = true;
        response.is_legal_advisory = false;
        response.content = localized_ungrounded_refusal(response.language);
        return response;
    }

    // 4. Ensure every verified citation appears in [FileName, Location] form (FR-7.3)
    if !response.is_refusal && !response.citations.is_empty() {
        let mut missing_tags = Vec::new();
        for c in &response.citations {
            let tag = format!("[{}, {}]", c.file_name, c.location);
            if !response.content.contains(&tag) && !missing_tags.contains(&tag) {
                missing_tags.push(tag);
            }
        }
        if !missing_tags.is_empty() {
            let header = match response.language {
                SupportedLanguage::En => "Sources",
                SupportedLanguage::Ta => "ஆதாரங்கள்",
                SupportedLanguage::TaEn => "Sources / ஆதாரங்கள்",
            };
            response
                .content
                .push_str(&format!("\n\n{header}: {}", missing_tags.join(", ")));
        }
    }

    // 5. Enforce indicator framing (FR-8.6): never allow guilt assertions
    if GUILT_ASSERTION_RE.is_match(&response.content) {
        response.content = GUILT_ASSERTION_RE
            .replace_all(
                &response.content,
                "shows an investigative indicator requiring IO verification regarding",
            )
            .into_owned();
    }
    response.content = response
        .content
        .replace(
            "குற்றவாளி என உறுதியானது",
            "விசாரணை அதிகாரியின் சரிபார்ப்புக்கான குறியீடு",
        )
        .replace(
            "குற்றம் நிரூபிக்கப்பட்டது",
            "விசாரணை அதிகாரியின் சரிபார்ப்புக்கான குறியீடு",
        );

    let discusses_patterns = response
        .tool_calls
        .iter()
        .any(|t| t.tool_name == "detect_patterns")
        || response.content.to_ascii_lowercase().contains("pattern")
        || response.content.to_ascii_lowercase().contains("indicator");
    if discusses_patterns && !response.is_refusal {
        let disc = build_indicator_disclaimer(response.language);
        if !response.content.contains("FR-8.6")
            && !response
                .content
                .to_ascii_lowercase()
                .contains("io verification")
            && !response.content.contains("சரிபார்ப்புக்கான குறியீடு")
        {
            response.content.push_str(&format!("\n\n{disc}"));
        }
    }

    // 6. OCR disclosure check (FR-6.5)
    let mut min_ocr_conf: Option<f32> = None;
    for c in &response.citations {
        if c.is_ocr_extract == Some(true) {
            let conf = c.ocr_confidence.unwrap_or(0.0);
            min_ocr_conf = Some(match min_ocr_conf {
                Some(prev) => prev.min(conf),
                None => conf,
            });
        }
    }
    if let Some(conf) = min_ocr_conf {
        response.is_ocr_sourced = true;
        response.ocr_confidence = Some(conf);
        if !response.content.contains("processed extract (OCR)") {
            let notice = build_ocr_notice(response.language, conf);
            response.content.push_str(&format!("\n\n{notice}"));
        }
    } else {
        response.is_ocr_sourced = false;
        response.ocr_confidence = None;
    }

    // 7. Mandatory Legal Cell advisory disclaimer when legal advice was requested (FR-10.2)
    if response.is_legal_advisory && !response.is_refusal {
        match response.language {
            SupportedLanguage::En => {
                if !response
                    .content
                    .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER)
                {
                    response
                        .content
                        .push_str(&format!("\n\n{MANDATORY_LEGAL_ADVISORY_DISCLAIMER}"));
                }
            }
            SupportedLanguage::Ta => {
                if !response
                    .content
                    .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA)
                {
                    response
                        .content
                        .push_str(&format!("\n\n{MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA}"));
                }
            }
            SupportedLanguage::TaEn => {
                if !response
                    .content
                    .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER)
                {
                    response
                        .content
                        .push_str(&format!("\n\n{MANDATORY_LEGAL_ADVISORY_DISCLAIMER}"));
                }
                if !response
                    .content
                    .contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA)
                {
                    response
                        .content
                        .push_str(&format!("\n{MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA}"));
                }
            }
        }
    }

    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{CaseStatus, EvidenceRecordType, SourceCitation};
    use crate::llm::service::CaseContextMetadata;
    use chrono::NaiveDate;
    use std::collections::HashMap;

    fn sample_context(file_id: Uuid) -> CaseEvidenceContext {
        let mut hashes = HashMap::new();
        hashes.insert(file_id, "a".repeat(64));
        CaseEvidenceContext {
            case_meta: CaseContextMetadata {
                case_id: Uuid::new_v4(),
                crime_number: "CR/2026/009".into(),
                incident_date: NaiveDate::from_ymd_opt(2026, 2, 1).unwrap(),
                police_station: "Cyber Crime PS".into(),
                district: "Chennai".into(),
                description: "Test case".into(),
                status: CaseStatus::Open,
            },
            evidence_files: vec![],
            file_hashes: hashes,
            cdr_records: vec![],
            ipdr_records: vec![],
            caf_records: vec![],
            bank_transactions: vec![],
            ocr_extracts: vec![],
            cross_case_matches: vec![],
            pattern_indicators: vec![],
        }
    }

    #[test]
    fn legal_request_detector_avoids_false_positives_on_transaction_and_contact() {
        assert!(!is_legal_advice_requested(
            "Show bank transactions and frequent contacts for 9876543210"
        ));
        assert!(!is_legal_advice_requested(
            "Show OCR extract and night call activity"
        ));
        assert!(is_legal_advice_requested(
            "What applicable legal sections apply to this case?"
        ));
        assert!(is_legal_advice_requested("BNS and IT Act 66D sections?"));
        assert!(is_legal_advice_requested(
            "இந்த வழக்கிற்கு பொருந்தும் சட்டப் பிரிவுகள் என்ன?"
        ));
    }

    #[test]
    fn strips_unprompted_legal_advice_and_enforces_ocr_notice() {
        let file_id = Uuid::new_v4();
        let ctx = sample_context(file_id);
        let cit = SourceCitation {
            citation_id: "c1".into(),
            case_id: ctx.case_meta.case_id,
            crime_number: "CR/2026/009".into(),
            evidence_file_id: file_id,
            file_name: "scanned_caf.pdf".into(),
            sha256_hash: "a".repeat(64),
            record_type: EvidenceRecordType::Caf,
            record_table: "ocr_extracts".into(),
            record_id: 1,
            location: "Page 1".into(),
            snippet: "Subscriber name Ravi".into(),
            is_cross_case: false,
            is_ocr_extract: Some(true),
            ocr_confidence: Some(0.84),
        };
        let raw = LlmResponse {
            content: "Subscriber is Ravi [scanned_caf.pdf, Page 1].\nYou should charge under IPC Section 420 and IT Act 66D.".into(),
            language: SupportedLanguage::En,
            citations: vec![cit],
            tool_calls: vec![],
            is_legal_advisory: true,
            is_refusal: false,
            is_ocr_sourced: false,
            ocr_confidence: None,
            model_name: "mock".into(),
            model_version: "1.0.0".into(),
        };

        let guarded = validate_and_enforce_guardrails("Who is the subscriber?", raw, &ctx);
        assert!(!guarded.is_legal_advisory);
        assert!(!guarded.content.contains("IPC"));
        assert!(!guarded.content.contains("66D"));
        assert!(guarded.is_ocr_sourced);
        assert_eq!(guarded.ocr_confidence, Some(0.84));
        assert!(guarded.content.contains("processed extract (OCR)"));
    }

    #[test]
    fn enforces_refusal_when_citations_are_fabricated() {
        let valid_id = Uuid::new_v4();
        let fake_id = Uuid::new_v4();
        let ctx = sample_context(valid_id);
        let fake_cit = SourceCitation {
            citation_id: "fake".into(),
            case_id: ctx.case_meta.case_id,
            crime_number: "CR/2026/009".into(),
            evidence_file_id: fake_id,
            file_name: "invented.csv".into(),
            sha256_hash: "b".repeat(64),
            record_type: EvidenceRecordType::Cdr,
            record_table: "cdr_records".into(),
            record_id: 999,
            location: "Row 999".into(),
            snippet: "Fake".into(),
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        };
        let raw = LlmResponse {
            content: "Suspect called 9999999999 [invented.csv, Row 999].".into(),
            language: SupportedLanguage::En,
            citations: vec![fake_cit],
            tool_calls: vec![],
            is_legal_advisory: false,
            is_refusal: false,
            is_ocr_sourced: false,
            ocr_confidence: None,
            model_name: "mock".into(),
            model_version: "1.0.0".into(),
        };

        let guarded = validate_and_enforce_guardrails("Did suspect call 9999999999?", raw, &ctx);
        assert!(guarded.is_refusal);
        assert!(guarded.citations.is_empty());
        assert!(!guarded.content.contains("9999999999"));
    }
}
