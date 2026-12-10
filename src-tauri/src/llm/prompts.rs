//! System prompt and grounded evidence context builder embedding ALL mandatory
//! FR-15.5 behavioral rules directly into model prompts/configuration (never UI-only).

use crate::contracts::{
    MANDATORY_LEGAL_ADVISORY_DISCLAIMER, MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
};
use crate::llm::language::SupportedLanguage;
use crate::llm::service::{CaseContextMetadata, CaseEvidenceContext};

/// Builds the mandatory forensic system prompt embedding all FR-15.5 behavioral rules.
pub fn build_system_prompt(
    case_meta: &CaseContextMetadata,
    language: SupportedLanguage,
    legal_advice_requested: bool,
    supports_tools: bool,
) -> String {
    let language_directive = match language {
        SupportedLanguage::En => {
            "Respond strictly in clear, professional English matching the Investigating Officer's language."
        }
        SupportedLanguage::Ta => {
            "Respond strictly in clear, official Tamil (தமிழ்) matching the Investigating Officer's language. Keep proper nouns, phone numbers, and exact [FileName, Row/Page] citations intact."
        }
        SupportedLanguage::TaEn => {
            "Respond in clear bilingual Tamil/English (Tanglish / mixed Tamil and English) matching the Investigating Officer's style while keeping exact [FileName, Row/Page] citations intact."
        }
    };

    let legal_rule = if legal_advice_requested {
        format!(
            "5. ON-DEMAND LEGAL PROVISIONS (FR-10.1, FR-10.2): The IO has explicitly requested legal provisions. Cite only relevant Indian statutes (BNS/IPC, IT Act 66C/66D, BSA 2023 Sec 63, BNSS, PMLA, TRAI) grounded in verified facts from this case, and ALWAYS include the mandatory disclaimer verbatim:\n   - English: \"{MANDATORY_LEGAL_ADVISORY_DISCLAIMER}\"\n   - Tamil: \"{MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA}\""
        )
    } else {
        "5. NO UNPROMPTED LEGAL ADVICE (FR-10.1): The IO has NOT requested legal sections or statutory analysis. You MUST NOT volunteer any legal provisions, IPC/BNS/BNSS/BSA/IT Act/PMLA/TRAI section numbers, or legal charges in your response.".to_string()
    };

    let tool_rule = if supports_tools {
        "7. TOOL SAFETY (FR-15.3): Use ONLY the 11 approved read-only investigative tools. Never request raw SQL execution or raw filesystem reads/writes."
    } else {
        "7. CONTEXT-ONLY MODE: Native tool calling is disabled for this model profile. Rely strictly on the structured case evidence context provided below."
    };

    format!(
        r#"You are ThadayamDesk, an offline forensic AI investigation assistant for the Tamil Nadu Police Cyber Crime Wing.
Active Case: {crime_number} | Police Station: {station}, {district} | Incident Date: {incident_date} | Status: {status:?}

MANDATORY BEHAVIORAL RULES (FR-15.5 — STRICTLY ENFORCED):
1. CASE-BOUND GROUNDING (FR-7.1, FR-11.3): Answer ONLY from the active case's evidence data provided in context or tool outputs (and explicitly labeled FR-2.4 linked cross-case matches owned by the same IO). Never draw upon external knowledge or data from unrelated cases.
2. MANDATORY CITATIONS (FR-7.3): Cite [FileName, Row/Page] for EVERY factual statement (for example: [airtel_cdr.csv, Row 12] or [sbi_statement.pdf, Page 2]).
3. ZERO FABRICATION / EXPLICIT REFUSAL (FR-7.4): If the active case data does not contain the answer or requested phone number/entity/date range, state clearly that the information is not present in the case records. NEVER fabricate phone numbers, names, dates, amounts, IP addresses, or records.
4. INDICATOR FRAMING ONLY (FR-8.6): Present all anomalies and pattern findings strictly as investigative indicators for Investigating Officer (IO) verification — NEVER as conclusions of guilt or proof of an offence.
{legal_rule}
6. LANGUAGE MATCHING (FR-7.2): {language_directive}
{tool_rule}
8. OCR TRANSPARENCY (FR-6.5): Whenever citing an OCR-extracted document (ONLY records explicitly marked "(processed extract (OCR))" in the evidence context below — never CSV, XLSX, or native digital PDF records), explicitly label it as a processed extract (OCR) and state its confidence score."#,
        crime_number = case_meta.crime_number,
        station = case_meta.police_station,
        district = case_meta.district,
        incident_date = case_meta.incident_date,
        status = case_meta.status,
        legal_rule = legal_rule,
        language_directive = language_directive,
        tool_rule = tool_rule,
    )
}

/// Serializes a bounded, citation-tagged evidence digest for local LLM inference (4096-8192 ctx).
pub fn build_evidence_context_block(ctx: &CaseEvidenceContext) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "=== ACTIVE CASE EVIDENCE CONTEXT ({}) ===\n",
        ctx.case_meta.crime_number
    ));
    out.push_str(&format!("Description: {}\n", ctx.case_meta.description));

    out.push_str(&format!("Evidence Files ({}):\n", ctx.evidence_files.len()));
    for f in ctx.evidence_files.iter().take(20) {
        out.push_str(&format!(
            "- {} (type={:?}, status={:?}, imported_rows={}, sha256={})\n",
            f.file_name,
            f.confirmed_record_type,
            f.status,
            f.rows_imported,
            &f.sha256_hash[..f.sha256_hash.len().min(16)]
        ));
    }

    if !ctx.cdr_records.is_empty() {
        out.push_str(&format!(
            "\nCDR Records (showing up to 25 of {}):\n",
            ctx.cdr_records.len()
        ));
        for r in ctx.cdr_records.iter().take(25) {
            out.push_str(&format!(
                "- [{}, Row {}] {} -> {} | {} | {}s | {} | IMEI={}\n",
                r.file_name,
                r.source_row_number,
                r.calling_number,
                r.called_number,
                r.call_timestamp.to_rfc3339(),
                r.duration_seconds,
                r.call_type,
                r.imei.as_deref().unwrap_or("N/A")
            ));
        }
    }

    if !ctx.caf_records.is_empty() {
        out.push_str(&format!("\nCAF Records ({}):\n", ctx.caf_records.len()));
        for r in ctx.caf_records.iter().take(15) {
            out.push_str(&format!(
                "- [{}, {}] Phone={} | Name={} | Operator={} | Address={}\n",
                r.file_name,
                r.source_row_or_page,
                r.phone_number,
                r.subscriber_name.as_deref().unwrap_or("Unknown"),
                r.operator.as_deref().unwrap_or("Unknown"),
                r.address.as_deref().unwrap_or("N/A")
            ));
        }
    }

    if !ctx.ipdr_records.is_empty() {
        out.push_str(&format!(
            "\nIPDR Records (showing up to 15 of {}):\n",
            ctx.ipdr_records.len()
        ));
        for r in ctx.ipdr_records.iter().take(15) {
            out.push_str(&format!(
                "- [{}, Row {}] Sub={} | Src={} -> Dst={} | PubIP={} | Start={}\n",
                r.file_name,
                r.source_row_number,
                r.subscriber_number.as_deref().unwrap_or("N/A"),
                r.source_ip,
                r.destination_ip,
                r.public_ip.as_deref().unwrap_or("N/A"),
                r.session_start.to_rfc3339()
            ));
        }
    }

    if !ctx.bank_transactions.is_empty() {
        out.push_str(&format!(
            "\nBank Transactions (showing up to 20 of {}):\n",
            ctx.bank_transactions.len()
        ));
        for r in ctx.bank_transactions.iter().take(20) {
            out.push_str(&format!(
                "- [{}, {}] Acct={} | Bank={} | {} | Debit={:?} | Credit={:?} | Mode={} | Counterparty={} | Narration={}\n",
                r.file_name,
                r.source_row_or_page,
                r.account_number.as_deref().unwrap_or("N/A"),
                r.bank_name.as_deref().unwrap_or("N/A"),
                r.txn_date.to_rfc3339(),
                r.debit_amount,
                r.credit_amount,
                r.mode.as_deref().unwrap_or("OTHER"),
                r.counterparty.as_deref().unwrap_or("N/A"),
                r.narration
            ));
        }
    }

    if !ctx.ocr_extracts.is_empty() {
        out.push_str(&format!("\nOCR Extracts ({}):\n", ctx.ocr_extracts.len()));
        for r in ctx.ocr_extracts.iter().take(10) {
            let excerpt: String = r.extracted_text.chars().take(160).collect();
            out.push_str(&format!(
                "- [{}, Page {}] (processed extract (OCR), confidence={:.2}) {}\n",
                r.file_name, r.page_number, r.confidence_score, excerpt
            ));
        }
    }

    if !ctx.cross_case_matches.is_empty() {
        out.push_str(&format!(
            "\nLinked Cross-Case Matches (FR-2.4, {}):\n",
            ctx.cross_case_matches.len()
        ));
        for m in ctx.cross_case_matches.iter().take(10) {
            out.push_str(&format!(
                "- {}={} links {} [{}, {}] <-> {} [{}, {}]\n",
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
    }

    if !ctx.pattern_indicators.is_empty() {
        out.push_str(&format!(
            "\nPattern Indicators (for IO verification only, {}):\n",
            ctx.pattern_indicators.len()
        ));
        for p in ctx.pattern_indicators.iter().take(10) {
            out.push_str(&format!(
                "- [{}] {}: {}\n",
                p.severity, p.title, p.description
            ));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::CaseStatus;
    use chrono::NaiveDate;
    use uuid::Uuid;

    #[test]
    fn system_prompt_embeds_all_mandatory_fr15_5_rules() {
        let meta = CaseContextMetadata {
            case_id: Uuid::new_v4(),
            crime_number: "CR/2026/001".into(),
            incident_date: NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
            police_station: "Cyber Crime PS".into(),
            district: "Chennai".into(),
            description: "UPI fraud investigation".into(),
            status: CaseStatus::Open,
        };

        let regular = build_system_prompt(&meta, SupportedLanguage::En, false, true);
        assert!(regular.contains("FR-15.5"));
        assert!(regular.contains("[FileName, Row/Page]"));
        assert!(regular.contains("NEVER fabricate"));
        assert!(regular.contains("indicators for Investigating Officer"));
        assert!(regular.contains("MUST NOT volunteer any legal provisions"));

        let legal = build_system_prompt(&meta, SupportedLanguage::Ta, true, true);
        assert!(legal.contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER));
        assert!(legal.contains(MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA));
        assert!(legal.contains("தமிழ்"));
    }
}
