//! Cross-Case Shared Indicator Correlation (FR-2.4).
//!
//! Strictly enforces officer-level isolation (`owner_user_id = $1`): discovers
//! shared PHONE, IMEI, BANK_ACCOUNT, NAME, and IP indicators across the same
//! Investigating Officer's other cases, returning complete `SourceCitation`
//! provenance for BOTH the active case and the matched case.

use crate::analysis::records_query::{
    fetch_record_snippet, format_citation_id, record_type_for_table,
};
use crate::contracts::{CrossCaseMatch, EvidenceRecordType, SourceCitation};
use crate::error::AppResult;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Find all cross-case indicator links between `active_case_id` and other cases
/// owned by `owner_user_id`.
pub async fn find_cross_case_links(
    pool: &PgPool,
    owner_user_id: Uuid,
    active_case_id: Uuid,
) -> AppResult<Vec<CrossCaseMatch>> {
    let rows = sqlx::query(
        r#"
        SELECT DISTINCT ON (a.indicator_type, a.normalized_value, b.case_id)
            a.indicator_type,
            a.normalized_value,
            a.case_id AS source_case_id,
            ca.crime_number AS source_crime_number,
            a.evidence_file_id AS source_file_id,
            efa.file_name AS source_file_name,
            efa.sha256_hash AS source_sha256,
            a.source_location AS source_location,
            a.record_table AS source_table,
            a.record_id AS source_record_id,
            b.case_id AS matched_case_id,
            cb.crime_number AS matched_crime_number,
            b.evidence_file_id AS matched_file_id,
            efb.file_name AS matched_file_name,
            efb.sha256_hash AS matched_sha256,
            b.source_location AS matched_location,
            b.record_table AS matched_table,
            b.record_id AS matched_record_id
        FROM case_indicators a
        JOIN case_indicators b
          ON a.owner_user_id = b.owner_user_id
         AND a.indicator_type = b.indicator_type
         AND a.normalized_value = b.normalized_value
         AND a.case_id <> b.case_id
        JOIN cases ca ON ca.id = a.case_id
        JOIN cases cb ON cb.id = b.case_id
        JOIN evidence_files efa ON efa.id = a.evidence_file_id
        JOIN evidence_files efb ON efb.id = b.evidence_file_id
        WHERE a.owner_user_id = $1
          AND a.case_id = $2
        ORDER BY a.indicator_type, a.normalized_value, b.case_id, a.id ASC, b.id ASC
        "#,
    )
    .bind(owner_user_id)
    .bind(active_case_id)
    .fetch_all(pool)
    .await?;

    let mut matches = Vec::with_capacity(rows.len());
    for r in rows {
        let indicator_type: String = r.try_get("indicator_type")?;
        let normalized_value: String = r.try_get("normalized_value")?;

        let source_case_id: Uuid = r.try_get("source_case_id")?;
        let source_crime_number: String = r.try_get("source_crime_number")?;
        let source_file_id: Uuid = r.try_get("source_file_id")?;
        let source_file_name: String = r.try_get("source_file_name")?;
        let source_sha256: String = r.try_get("source_sha256")?;
        let source_location: String = r.try_get("source_location")?;
        let source_table: String = r.try_get("source_table")?;
        let source_record_id: i64 = r.try_get("source_record_id")?;

        let matched_case_id: Uuid = r.try_get("matched_case_id")?;
        let matched_crime_number: String = r.try_get("matched_crime_number")?;
        let matched_file_id: Uuid = r.try_get("matched_file_id")?;
        let matched_file_name: String = r.try_get("matched_file_name")?;
        let matched_sha256: String = r.try_get("matched_sha256")?;
        let matched_location: String = r.try_get("matched_location")?;
        let matched_table: String = r.try_get("matched_table")?;
        let matched_record_id: i64 = r.try_get("matched_record_id")?;

        let source_snippet = fetch_record_snippet(pool, &source_table, source_record_id).await?;
        let matched_snippet = fetch_record_snippet(pool, &matched_table, matched_record_id).await?;

        let source_citation = SourceCitation {
            citation_id: format_citation_id(&source_table, source_record_id),
            case_id: source_case_id,
            crime_number: source_crime_number.clone(),
            evidence_file_id: source_file_id,
            file_name: source_file_name,
            sha256_hash: source_sha256,
            record_type: record_type_for_table(&source_table).unwrap_or(EvidenceRecordType::Other),
            record_table: source_table,
            record_id: source_record_id,
            location: source_location,
            snippet: source_snippet,
            is_cross_case: false,
            is_ocr_extract: None,
            ocr_confidence: None,
        };

        let matched_citation = SourceCitation {
            citation_id: format_citation_id(&matched_table, matched_record_id),
            case_id: matched_case_id,
            crime_number: matched_crime_number.clone(),
            evidence_file_id: matched_file_id,
            file_name: matched_file_name,
            sha256_hash: matched_sha256,
            record_type: record_type_for_table(&matched_table).unwrap_or(EvidenceRecordType::Other),
            record_table: matched_table,
            record_id: matched_record_id,
            location: matched_location,
            snippet: matched_snippet,
            is_cross_case: true,
            is_ocr_extract: None,
            ocr_confidence: None,
        };

        matches.push(CrossCaseMatch {
            indicator_type,
            normalized_value,
            source_case_id,
            source_crime_number,
            source_citation,
            matched_case_id,
            matched_crime_number,
            matched_citation,
        });
    }

    Ok(matches)
}

/// Filter cross-case links to those matching any indicator in `target_values`.
pub async fn find_cross_case_links_for_values(
    pool: &PgPool,
    owner_user_id: Uuid,
    active_case_id: Uuid,
    target_values: &[String],
) -> AppResult<Vec<CrossCaseMatch>> {
    if target_values.is_empty() {
        return Ok(Vec::new());
    }
    let all = find_cross_case_links(pool, owner_user_id, active_case_id).await?;
    let wanted: std::collections::HashSet<String> = target_values
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .collect();
    Ok(all
        .into_iter()
        .filter(|m| wanted.contains(&m.normalized_value.trim().to_ascii_uppercase()))
        .collect())
}
