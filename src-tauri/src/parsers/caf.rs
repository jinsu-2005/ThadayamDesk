//! Customer Application Form (CAF) Parser (FR-5.3).
//!
//! Extracts subscriber identity, activation metadata, SIM ICCID, and activation
//! IMEI from CSV, XLSX, XLS, and native text-layer PDFs (`lopdf`), preserving
//! exact `source_row_or_page` provenance (`Row N` or `Page N`).

use crate::contracts::RejectedRowInfo;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::normalizers::{
    normalize_iccid, normalize_imei, normalize_indian_phone, sniff_telecom_operator,
    truncate_excerpt,
};
use crate::parsers::tabular::{
    canonical_header, extract_pdf_pages_text, is_blank_row, read_tabular_rows, row_excerpt,
};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ParsedCafRow {
    pub source_row_or_page: String,
    pub phone_number: String,
    pub subscriber_name: Option<String>,
    pub father_or_spouse_name: Option<String>,
    pub date_of_birth: Option<String>,
    pub address: Option<String>,
    pub id_type: Option<String>,
    pub id_number: Option<String>,
    pub sim_iccid: Option<String>,
    pub imei_at_activation: Option<String>,
    pub activation_date: Option<String>,
    pub operator: Option<String>,
    pub circle: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CafParseOutput {
    pub records: Vec<ParsedCafRow>,
    pub rows_read: i32,
    pub rejected_rows: Vec<RejectedRowInfo>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct CafColumns {
    phone: Option<usize>,
    subscriber_name: Option<usize>,
    father_or_spouse: Option<usize>,
    dob: Option<usize>,
    address: Option<usize>,
    id_type: Option<usize>,
    id_number: Option<usize>,
    sim_iccid: Option<usize>,
    imei: Option<usize>,
    activation_date: Option<usize>,
    operator: Option<usize>,
    circle: Option<usize>,
}

impl CafColumns {
    fn has_required(&self) -> bool {
        self.phone.is_some()
            && (self.subscriber_name.is_some()
                || self.address.is_some()
                || self.sim_iccid.is_some()
                || self.id_number.is_some())
    }

    fn matched_count(&self) -> usize {
        [
            self.phone,
            self.subscriber_name,
            self.father_or_spouse,
            self.dob,
            self.address,
            self.id_type,
            self.id_number,
            self.sim_iccid,
            self.imei,
            self.activation_date,
            self.operator,
            self.circle,
        ]
        .into_iter()
        .flatten()
        .count()
    }
}

fn map_caf_header(cells: &[String]) -> CafColumns {
    let mut cols = CafColumns::default();
    for (idx, raw) in cells.iter().enumerate() {
        let h = canonical_header(raw);
        if h.is_empty() {
            continue;
        }
        if cols.phone.is_none()
            && matches!(
                h.as_str(),
                "phone number"
                    | "phone no"
                    | "mobile number"
                    | "mobile no"
                    | "msisdn"
                    | "subscriber number"
                    | "telephone number"
                    | "connection number"
            )
        {
            cols.phone = Some(idx);
            continue;
        }
        if cols.subscriber_name.is_none()
            && matches!(
                h.as_str(),
                "subscriber name" | "customer name" | "name" | "full name" | "applicant name"
            )
        {
            cols.subscriber_name = Some(idx);
            continue;
        }
        if cols.father_or_spouse.is_none()
            && matches!(
                h.as_str(),
                "father or spouse name"
                    | "father spouse name"
                    | "father name"
                    | "father husband name"
                    | "fathers name"
                    | "spouse name"
                    | "guardian name"
                    | "s o w o"
            )
        {
            cols.father_or_spouse = Some(idx);
            continue;
        }
        if cols.dob.is_none() && matches!(h.as_str(), "date of birth" | "dob" | "birth date") {
            cols.dob = Some(idx);
            continue;
        }
        if cols.address.is_none()
            && matches!(
                h.as_str(),
                "address"
                    | "permanent address"
                    | "local address"
                    | "residential address"
                    | "subscriber address"
                    | "customer address"
            )
        {
            cols.address = Some(idx);
            continue;
        }
        if cols.id_type.is_none()
            && matches!(
                h.as_str(),
                "id type"
                    | "poi type"
                    | "id proof"
                    | "id proof type"
                    | "document type"
                    | "kyc id type"
            )
        {
            cols.id_type = Some(idx);
            continue;
        }
        if cols.id_number.is_none()
            && matches!(
                h.as_str(),
                "id number"
                    | "id no"
                    | "poi number"
                    | "poi no"
                    | "id proof number"
                    | "document number"
                    | "kyc id number"
            )
        {
            cols.id_number = Some(idx);
            continue;
        }
        if cols.sim_iccid.is_none()
            && matches!(
                h.as_str(),
                "sim iccid" | "iccid" | "sim number" | "sim no" | "sim serial" | "imsi iccid"
            )
        {
            cols.sim_iccid = Some(idx);
            continue;
        }
        if cols.imei.is_none()
            && matches!(
                h.as_str(),
                "imei at activation"
                    | "activation imei"
                    | "imei"
                    | "handset imei"
                    | "device imei"
                    | "imei no"
            )
        {
            cols.imei = Some(idx);
            continue;
        }
        if cols.activation_date.is_none()
            && matches!(
                h.as_str(),
                "activation date"
                    | "date of activation"
                    | "activated on"
                    | "connection date"
                    | "caf date"
            )
        {
            cols.activation_date = Some(idx);
            continue;
        }
        if cols.operator.is_none()
            && matches!(
                h.as_str(),
                "operator" | "tsp" | "service provider" | "telecom operator"
            )
        {
            cols.operator = Some(idx);
            continue;
        }
        if cols.circle.is_none()
            && matches!(h.as_str(), "circle" | "lsa" | "telecom circle" | "state")
        {
            cols.circle = Some(idx);
        }
    }
    cols
}

fn clean_opt(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty()
        || matches!(
            t.to_ascii_lowercase().as_str(),
            "-" | "--" | "n/a" | "na" | "null"
        )
    {
        None
    } else {
        Some(t.to_string())
    }
}

/// Parse a CAF file (CSV, XLSX, XLS, or native text-layer PDF) strictly read-only.
pub fn parse_caf_file(path: &Path) -> AppResult<CafParseOutput> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "csv" | "txt" | "tsv" | "xlsx" | "xls" | "xlsb" | "ods" => parse_caf_tabular(path),
        "pdf" => parse_caf_pdf(path),
        other => Err(AppError::new(
            ErrorCode::UnsupportedFile,
            format!("Unsupported CAF format '.{other}' for {}", path.display()),
        )),
    }
}

fn parse_caf_tabular(path: &Path) -> AppResult<CafParseOutput> {
    let rows = read_tabular_rows(path)?;
    let mut warnings = Vec::new();
    let mut rejected_rows = Vec::new();
    let mut records = Vec::new();
    let mut file_operator: Option<String> = None;

    let mut header_pos: Option<usize> = None;
    let mut cols = CafColumns::default();
    let mut best_partial: Option<(usize, usize)> = None;
    let mut scanned = 0usize;

    for (idx, row) in rows.iter().enumerate() {
        if is_blank_row(&row.cells) {
            continue;
        }
        scanned += 1;
        let candidate = map_caf_header(&row.cells);
        if candidate.has_required() {
            header_pos = Some(idx);
            cols = candidate;
            break;
        }
        if file_operator.is_none() {
            file_operator = sniff_telecom_operator(&row.cells.join(" "));
        }
        let score = candidate.matched_count();
        if score > best_partial.map(|b| b.1).unwrap_or(0) {
            best_partial = Some((idx, score));
        }
        if scanned >= 40 {
            break;
        }
    }

    let Some(hdr_idx) = header_pos else {
        let reason = "Unexpected CAF headers: could not detect phone_number and subscriber fields"
            .to_string();
        warnings.push(reason.clone());
        let mut rows_read = 0i32;
        if let Some((partial_idx, _)) = best_partial {
            for r in rows.iter().skip(partial_idx + 1) {
                if is_blank_row(&r.cells) {
                    continue;
                }
                rows_read += 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: r.row_number,
                    raw_excerpt: row_excerpt(&r.cells),
                    reason: reason.clone(),
                });
            }
            if rows_read == 0 {
                rows_read = 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: rows[partial_idx].row_number,
                    raw_excerpt: row_excerpt(&rows[partial_idx].cells),
                    reason,
                });
            }
        } else if let Some(first) = rows.iter().find(|r| !is_blank_row(&r.cells)) {
            rows_read = 1;
            rejected_rows.push(RejectedRowInfo {
                row_number: first.row_number,
                raw_excerpt: row_excerpt(&first.cells),
                reason,
            });
        }
        return Ok(CafParseOutput {
            records,
            rows_read,
            rejected_rows,
            warnings,
        });
    };

    let mut rows_read = 0i32;
    for row in rows.iter().skip(hdr_idx + 1) {
        if is_blank_row(&row.cells) {
            continue;
        }
        rows_read += 1;
        let cell_at = |idx: Option<usize>| -> &str {
            idx.and_then(|i| row.cells.get(i))
                .map(|s| s.trim())
                .unwrap_or("")
        };

        let phone_raw = cell_at(cols.phone);
        let Some(phone) = normalize_indian_phone(phone_raw) else {
            rejected_rows.push(RejectedRowInfo {
                row_number: row.row_number,
                raw_excerpt: row_excerpt(&row.cells),
                reason: format!(
                    "Missing or invalid CAF phone number '{}'",
                    truncate_excerpt(phone_raw, 40)
                ),
            });
            continue;
        };

        let iccid_raw = cell_at(cols.sim_iccid);
        let sim_iccid = if clean_opt(iccid_raw).is_some() {
            match normalize_iccid(iccid_raw) {
                Some(v) => Some(v),
                None => {
                    warnings.push(format!(
                        "Row {}: invalid SIM ICCID '{}' (expected 18-22 digits)",
                        row.row_number,
                        truncate_excerpt(iccid_raw, 32)
                    ));
                    Some(iccid_raw.to_string())
                }
            }
        } else {
            None
        };

        let imei_raw = cell_at(cols.imei);
        let imei_at_activation = if clean_opt(imei_raw).is_some() {
            match normalize_imei(imei_raw) {
                Some(norm) => {
                    if let Some(w) = norm.warning {
                        warnings.push(format!("Row {}: {w}", row.row_number));
                    }
                    Some(norm.imei)
                }
                None => {
                    warnings.push(format!(
                        "Row {}: ignored malformed activation IMEI '{}'",
                        row.row_number,
                        truncate_excerpt(imei_raw, 32)
                    ));
                    None
                }
            }
        } else {
            None
        };

        let operator = clean_opt(cell_at(cols.operator)).or_else(|| file_operator.clone());

        records.push(ParsedCafRow {
            source_row_or_page: format!("Row {}", row.row_number),
            phone_number: phone.normalized,
            subscriber_name: clean_opt(cell_at(cols.subscriber_name)),
            father_or_spouse_name: clean_opt(cell_at(cols.father_or_spouse)),
            date_of_birth: clean_opt(cell_at(cols.dob)),
            address: clean_opt(cell_at(cols.address)),
            id_type: clean_opt(cell_at(cols.id_type)),
            id_number: clean_opt(cell_at(cols.id_number)),
            sim_iccid,
            imei_at_activation,
            activation_date: clean_opt(cell_at(cols.activation_date)),
            operator,
            circle: clean_opt(cell_at(cols.circle)),
        });
    }

    Ok(CafParseOutput {
        records,
        rows_read,
        rejected_rows,
        warnings,
    })
}

fn parse_caf_pdf(path: &Path) -> AppResult<CafParseOutput> {
    let pages = extract_pdf_pages_text(path)?;
    let mut records = Vec::new();
    let mut rejected_rows = Vec::new();
    let mut warnings = Vec::new();
    let mut rows_read = 0i32;

    for (page_num, text) in pages {
        if text.trim().is_empty() {
            warnings.push(format!(
                "Page {page_num} contains no selectable text layer (may require OCR)"
            ));
            continue;
        }
        rows_read += 1;

        let mut phone_number: Option<String> = None;
        let mut subscriber_name: Option<String> = None;
        let mut father_or_spouse_name: Option<String> = None;
        let mut date_of_birth: Option<String> = None;
        let mut address: Option<String> = None;
        let mut id_type: Option<String> = None;
        let mut id_number: Option<String> = None;
        let mut sim_iccid: Option<String> = None;
        let mut imei_at_activation: Option<String> = None;
        let mut activation_date: Option<String> = None;
        let mut operator: Option<String> = sniff_telecom_operator(&text);
        let mut circle: Option<String> = None;

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_key, raw_val)) = split_key_value_line(trimmed) else {
                continue;
            };
            let key = canonical_header(raw_key);
            let val = raw_val.trim();
            if val.is_empty() {
                continue;
            }

            if phone_number.is_none()
                && matches!(
                    key.as_str(),
                    "mobile number"
                        | "mobile no"
                        | "phone number"
                        | "phone no"
                        | "msisdn"
                        | "subscriber number"
                )
            {
                phone_number = normalize_indian_phone(val).map(|p| p.normalized);
            } else if subscriber_name.is_none()
                && matches!(
                    key.as_str(),
                    "subscriber name" | "customer name" | "name" | "applicant name"
                )
            {
                subscriber_name = clean_opt(val);
            } else if father_or_spouse_name.is_none()
                && matches!(
                    key.as_str(),
                    "father or spouse name"
                        | "father spouse name"
                        | "father name"
                        | "father husband name"
                        | "spouse name"
                )
            {
                father_or_spouse_name = clean_opt(val);
            } else if date_of_birth.is_none() && matches!(key.as_str(), "date of birth" | "dob") {
                date_of_birth = clean_opt(val);
            } else if address.is_none()
                && matches!(
                    key.as_str(),
                    "address" | "permanent address" | "local address" | "residential address"
                )
            {
                address = clean_opt(val);
            } else if id_type.is_none()
                && matches!(
                    key.as_str(),
                    "id type" | "poi type" | "id proof type" | "id proof"
                )
            {
                id_type = clean_opt(val);
            } else if id_number.is_none()
                && matches!(
                    key.as_str(),
                    "id number" | "id no" | "poi number" | "id proof number"
                )
            {
                id_number = clean_opt(val);
            } else if sim_iccid.is_none()
                && matches!(
                    key.as_str(),
                    "sim iccid" | "iccid" | "sim number" | "sim no"
                )
            {
                sim_iccid = normalize_iccid(val).or_else(|| clean_opt(val));
            } else if imei_at_activation.is_none()
                && matches!(
                    key.as_str(),
                    "imei at activation" | "activation imei" | "imei" | "handset imei"
                )
            {
                if let Some(norm) = normalize_imei(val) {
                    if let Some(w) = norm.warning {
                        warnings.push(format!("Page {page_num}: {w}"));
                    }
                    imei_at_activation = Some(norm.imei);
                }
            } else if activation_date.is_none()
                && matches!(
                    key.as_str(),
                    "activation date" | "date of activation" | "activated on"
                )
            {
                activation_date = clean_opt(val);
            } else if matches!(key.as_str(), "operator" | "tsp" | "service provider") {
                if let Some(op) = clean_opt(val) {
                    operator = Some(op);
                }
            } else if circle.is_none()
                && matches!(key.as_str(), "circle" | "lsa" | "telecom circle")
            {
                circle = clean_opt(val);
            }
        }

        if let Some(phone) = phone_number {
            records.push(ParsedCafRow {
                source_row_or_page: format!("Page {page_num}"),
                phone_number: phone,
                subscriber_name,
                father_or_spouse_name,
                date_of_birth,
                address,
                id_type,
                id_number,
                sim_iccid,
                imei_at_activation,
                activation_date,
                operator,
                circle,
            });
        } else {
            rejected_rows.push(RejectedRowInfo {
                row_number: page_num,
                raw_excerpt: truncate_excerpt(&text.replace('\n', " | "), 280),
                reason: format!("Page {page_num}: could not extract valid CAF phone_number"),
            });
        }
    }

    Ok(CafParseOutput {
        records,
        rows_read,
        rejected_rows,
        warnings,
    })
}

fn split_key_value_line(line: &str) -> Option<(&str, &str)> {
    if let Some((k, v)) = line.split_once(':') {
        if !k.trim().is_empty() && !v.trim().is_empty() {
            return Some((k.trim(), v.trim()));
        }
    }
    if let Some((k, v)) = line.split_once(" - ") {
        if !k.trim().is_empty() && !v.trim().is_empty() {
            return Some((k.trim(), v.trim()));
        }
    }
    None
}
