//! Shared citation resolution for real generative LLM providers (Local Ollama & Google AI Studio).
//! Maps `[FileName, Location]` tags emitted by models strictly back to verified records
//! inside the active case's `CaseEvidenceContext` — never inventing or fabricating sources.

use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashSet;

use crate::contracts::{EvidenceRecordType, SourceCitation};
use crate::llm::service::CaseEvidenceContext;

/// Matches `[FileName, Row 42]`, `[FileName, Page 2]`, `[FileName, Page 2, Row 5]`, etc.
static INLINE_CITATION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[([^\[\],]+\.[A-Za-z0-9]{2,6}),\s*([^\[\]]+?)\]").expect("valid citation regex")
});

/// Matches any 10-digit Indian mobile number mentioned in a user query or response.
static PHONE_10_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\b([6-9]\d{9})\b").expect("valid phone regex"));

fn normalize_loc(raw: &str) -> String {
    raw.trim()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn extract_row_number(location: &str) -> Option<i32> {
    let lower = location.to_ascii_lowercase();
    let idx = lower.find("row ")?;
    let rest = lower[idx + 4..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i32>().ok()
}

fn extract_page_number(location: &str) -> Option<i32> {
    let lower = location.to_ascii_lowercase();
    let idx = lower.find("page ")?;
    let rest = lower[idx + 5..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i32>().ok()
}

/// Resolves `[FileName, Location]` citations strictly against `CaseEvidenceContext`.
/// Also supports verified case-file mentions when a real LLM summarizes evidence files
/// without inventing any unseen entities.
pub fn resolve_citations_from_content(
    content: &str,
    ctx: &CaseEvidenceContext,
) -> Vec<SourceCitation> {
    let mut citations = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for cap in INLINE_CITATION_RE.captures_iter(content) {
        let file_name = cap[1].trim();
        let location = cap[2].trim();
        let norm_loc = normalize_loc(location);
        let key = format!("{}|{}", file_name.to_ascii_lowercase(), norm_loc);
        if !seen.insert(key) {
            continue;
        }

        // 1. Match CDR by exact file + row number
        if let Some(row_num) = extract_row_number(location) {
            if let Some(cdr) = ctx.cdr_records.iter().find(|r| {
                r.file_name.eq_ignore_ascii_case(file_name) && r.source_row_number == row_num
            }) {
                citations.push(cdr_citation(cdr, ctx));
                continue;
            }
            if let Some(ipdr) = ctx.ipdr_records.iter().find(|r| {
                r.file_name.eq_ignore_ascii_case(file_name) && r.source_row_number == row_num
            }) {
                citations.push(ipdr_citation(ipdr, ctx));
                continue;
            }
        }

        // 2. Match CAF by file + normalized location (or row number)
        if let Some(caf) = ctx.caf_records.iter().find(|r| {
            r.file_name.eq_ignore_ascii_case(file_name)
                && (normalize_loc(&r.source_row_or_page) == norm_loc
                    || extract_row_number(location).is_some()
                        && extract_row_number(&r.source_row_or_page)
                            == extract_row_number(location))
        }) {
            citations.push(caf_citation(caf, ctx));
            continue;
        }

        // 3. Match Bank transaction by file + normalized location (including "Page 2, Row 5")
        if let Some(bank) = ctx.bank_transactions.iter().find(|r| {
            r.file_name.eq_ignore_ascii_case(file_name)
                && (normalize_loc(&r.source_row_or_page) == norm_loc
                    || (extract_row_number(location).is_some()
                        && extract_row_number(&r.source_row_or_page)
                            == extract_row_number(location)))
        }) {
            citations.push(bank_citation(bank, ctx));
            continue;
        }

        // 4. Match OCR extract by file + page number
        if let Some(page_num) = extract_page_number(location) {
            if let Some(ocr) = ctx.ocr_extracts.iter().find(|r| {
                r.file_name.eq_ignore_ascii_case(file_name) && r.page_number == page_num
            }) {
                citations.push(SourceCitation {
                    citation_id: format!("ocr:{}:{}", ocr.evidence_file_id, ocr.page_number),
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

        // 5. Match cross-case citations
        if let Some(m) = ctx.cross_case_matches.iter().find(|m| {
            (m.source_citation.file_name.eq_ignore_ascii_case(file_name)
                && normalize_loc(&m.source_citation.location) == norm_loc)
                || (m.matched_citation.file_name.eq_ignore_ascii_case(file_name)
                    && normalize_loc(&m.matched_citation.location) == norm_loc)
        }) {
            let c = if m.matched_citation.file_name.eq_ignore_ascii_case(file_name)
                && normalize_loc(&m.matched_citation.location) == norm_loc
            {
                m.matched_citation.clone()
            } else {
                m.source_citation.clone()
            };
            citations.push(c);
        }
    }

    // 6. Fallback grounding for real LLMs that reference actual case entities/files
    // without using exact bracket syntax (only if NO unseen phone numbers were requested).
    if citations.is_empty() {
        let lower_content = content.to_ascii_lowercase();
        let mut fallback = Vec::new();
        let mut seen_ids = HashSet::new();

        // Check if content mentions real phone numbers present in CDR/CAF
        for cap in PHONE_10_RE.captures_iter(content) {
            let num = &cap[1];
            if let Some(cdr) = ctx
                .cdr_records
                .iter()
                .find(|r| r.calling_number == num || r.called_number == num)
            {
                let c = cdr_citation(cdr, ctx);
                if seen_ids.insert(c.citation_id.clone()) {
                    fallback.push(c);
                }
            }
            if let Some(caf) = ctx.caf_records.iter().find(|r| r.phone_number == num) {
                let c = caf_citation(caf, ctx);
                if seen_ids.insert(c.citation_id.clone()) {
                    fallback.push(c);
                }
            }
        }

        // Check if content explicitly references any loaded evidence file name
        for ef in &ctx.evidence_files {
            if lower_content.contains(&ef.file_name.to_ascii_lowercase()) {
                if let Some(cdr) = ctx.cdr_records.iter().find(|r| r.evidence_file_id == ef.id) {
                    let c = cdr_citation(cdr, ctx);
                    if seen_ids.insert(c.citation_id.clone()) {
                        fallback.push(c);
                    }
                } else if let Some(ipdr) =
                    ctx.ipdr_records.iter().find(|r| r.evidence_file_id == ef.id)
                {
                    let c = ipdr_citation(ipdr, ctx);
                    if seen_ids.insert(c.citation_id.clone()) {
                        fallback.push(c);
                    }
                } else if let Some(caf) =
                    ctx.caf_records.iter().find(|r| r.evidence_file_id == ef.id)
                {
                    let c = caf_citation(caf, ctx);
                    if seen_ids.insert(c.citation_id.clone()) {
                        fallback.push(c);
                    }
                } else if let Some(bank) = ctx
                    .bank_transactions
                    .iter()
                    .find(|r| r.evidence_file_id == ef.id)
                {
                    let c = bank_citation(bank, ctx);
                    if seen_ids.insert(c.citation_id.clone()) {
                        fallback.push(c);
                    }
                }
            }
        }

        fallback.truncate(6);
        citations.extend(fallback);
    }

    citations
}

/// Checks whether a user query asks about a specific 10-digit mobile number
/// that does NOT exist anywhere in the active case's records (forcing refusal).
pub fn query_mentions_missing_phone(user_query: &str, ctx: &CaseEvidenceContext) -> bool {
    let mut found_any = false;
    for cap in PHONE_10_RE.captures_iter(user_query) {
        found_any = true;
        let num = &cap[1];
        let exists = ctx
            .cdr_records
            .iter()
            .any(|r| r.calling_number == num || r.called_number == num)
            || ctx.caf_records.iter().any(|r| r.phone_number == num)
            || ctx
                .ipdr_records
                .iter()
                .any(|r| r.subscriber_number.as_deref() == Some(num))
            || ctx
                .bank_transactions
                .iter()
                .any(|r| r.narration.contains(num));
        if exists {
            return false;
        }
    }
    found_any
}

fn cdr_citation(cdr: &crate::contracts::CdrRecord, ctx: &CaseEvidenceContext) -> SourceCitation {
    SourceCitation {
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
            cdr.calling_number, cdr.called_number, cdr.call_type, cdr.duration_seconds
        ),
        is_cross_case: false,
        is_ocr_extract: None,
        ocr_confidence: None,
    }
}

fn ipdr_citation(
    ipdr: &crate::contracts::IpdrRecord,
    ctx: &CaseEvidenceContext,
) -> SourceCitation {
    SourceCitation {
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
    }
}

fn caf_citation(caf: &crate::contracts::CafRecord, ctx: &CaseEvidenceContext) -> SourceCitation {
    SourceCitation {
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
    }
}

fn bank_citation(
    bank: &crate::contracts::BankTransactionRecord,
    ctx: &CaseEvidenceContext,
) -> SourceCitation {
    SourceCitation {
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
    }
}
