//! Telecom CDR Parser (FR-5.1, FR-5.5, FR-5.6).
//!
//! Supports CSV (streaming for 100k+ row throughput), XLSX, and XLS across
//! Jio, Airtel, Vi, and BSNL column aliases, automatic metadata-row skipping,
//! separate Date+Time or combined DateTime columns, exact 1-based physical
//! `source_row_number` provenance, duplicate flagging, and zero silent drops.

use crate::contracts::RejectedRowInfo;
use crate::error::AppResult;
use crate::parsers::normalizers::{
    normalize_call_type, normalize_cell_id, normalize_imei, normalize_imsi, normalize_indian_phone,
    parse_duration_seconds, parse_indian_date_and_time, parse_indian_timestamp,
    sniff_telecom_operator, truncate_excerpt,
};
use crate::parsers::tabular::{
    canonical_header, is_blank_row, read_tabular_rows, row_excerpt, stream_csv_rows, NumberedRow,
};
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ParsedCdrRow {
    pub source_row_number: i32,
    pub calling_number: String,
    pub called_number: String,
    pub call_timestamp: DateTime<Utc>,
    pub duration_seconds: i32,
    pub call_type: String,
    pub imei: Option<String>,
    pub imsi: Option<String>,
    pub cell_id: Option<String>,
    pub tower_location: Option<String>,
    pub operator: Option<String>,
    pub raw_calling_number: String,
    pub raw_called_number: String,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct CdrParseOutput {
    pub records: Vec<ParsedCdrRow>,
    pub rows_read: i32,
    pub rows_duplicate: i32,
    pub rejected_rows: Vec<RejectedRowInfo>,
    pub warnings: Vec<String>,
    pub detected_header_row: Option<i32>,
}

#[derive(Debug, Clone, Default)]
struct CdrColumns {
    calling: Option<usize>,
    called: Option<usize>,
    datetime: Option<usize>,
    date: Option<usize>,
    time: Option<usize>,
    duration: Option<usize>,
    call_type: Option<usize>,
    imei: Option<usize>,
    imsi: Option<usize>,
    cell_id: Option<usize>,
    tower_location: Option<usize>,
    operator: Option<usize>,
}

impl CdrColumns {
    fn has_required(&self) -> bool {
        self.calling.is_some()
            && self.called.is_some()
            && (self.datetime.is_some() || self.date.is_some())
    }

    fn missing_required_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.calling.is_none() {
            missing.push("calling_number");
        }
        if self.called.is_none() {
            missing.push("called_number");
        }
        if self.datetime.is_none() && self.date.is_none() {
            missing.push("call_timestamp/call_date");
        }
        missing
    }

    fn matched_count(&self) -> usize {
        [
            self.calling,
            self.called,
            self.datetime,
            self.date,
            self.time,
            self.duration,
            self.call_type,
            self.imei,
            self.imsi,
            self.cell_id,
            self.tower_location,
            self.operator,
        ]
        .into_iter()
        .flatten()
        .count()
    }
}

#[derive(Hash, PartialEq, Eq)]
struct CdrDedupKey {
    calling: String,
    called: String,
    ts_secs: i64,
    duration: i32,
    call_type: String,
    imei: Option<String>,
    cell_id: Option<String>,
}

fn map_cdr_header(cells: &[String]) -> CdrColumns {
    let mut cols = CdrColumns::default();
    let mut start_time_candidate: Option<usize> = None;

    for (idx, raw) in cells.iter().enumerate() {
        let h = canonical_header(raw);
        if h.is_empty() {
            continue;
        }
        if cols.calling.is_none()
            && matches!(
                h.as_str(),
                "calling party"
                    | "calling party number"
                    | "calling number"
                    | "calling no"
                    | "calling msisdn"
                    | "a party"
                    | "a party number"
                    | "a party no"
                    | "aparty"
                    | "msisdn"
                    | "caller"
                    | "caller number"
                    | "from number"
                    | "originating number"
                    | "subscriber number"
                    | "target number"
                    | "mobile number"
            )
        {
            cols.calling = Some(idx);
            continue;
        }
        if cols.called.is_none()
            && matches!(
                h.as_str(),
                "called party"
                    | "called party number"
                    | "called number"
                    | "called no"
                    | "called msisdn"
                    | "b party"
                    | "b party number"
                    | "b party no"
                    | "bparty"
                    | "other party"
                    | "other party number"
                    | "callee"
                    | "to number"
                    | "terminating number"
                    | "dialed number"
                    | "dialled number"
                    | "destination number"
                    | "connected number"
            )
        {
            cols.called = Some(idx);
            continue;
        }
        if cols.datetime.is_none()
            && matches!(
                h.as_str(),
                "date time"
                    | "date and time"
                    | "call date time"
                    | "call date and time"
                    | "call start datetime"
                    | "start datetime"
                    | "timestamp"
                    | "call timestamp"
                    | "datetime"
                    | "event datetime"
            )
        {
            cols.datetime = Some(idx);
            continue;
        }
        if cols.date.is_none()
            && matches!(
                h.as_str(),
                "call date" | "date" | "start date" | "event date" | "usage date"
            )
        {
            cols.date = Some(idx);
            continue;
        }
        if cols.time.is_none()
            && matches!(
                h.as_str(),
                "call time" | "time" | "event time" | "usage time"
            )
        {
            cols.time = Some(idx);
            continue;
        }
        if start_time_candidate.is_none() && matches!(h.as_str(), "start time" | "call start time")
        {
            start_time_candidate = Some(idx);
            continue;
        }
        if cols.duration.is_none()
            && matches!(
                h.as_str(),
                "duration"
                    | "duration sec"
                    | "duration secs"
                    | "duration s"
                    | "duration in sec"
                    | "duration in seconds"
                    | "dur"
                    | "dur s"
                    | "dur sec"
                    | "call duration"
                    | "call duration sec"
                    | "call duration in sec"
                    | "call dur"
                    | "seconds"
                    | "sec"
                    | "talk time"
            )
        {
            cols.duration = Some(idx);
            continue;
        }
        if cols.call_type.is_none()
            && matches!(
                h.as_str(),
                "call type"
                    | "service type"
                    | "direction"
                    | "call direction"
                    | "type"
                    | "event type"
                    | "record type"
                    | "usage type"
            )
        {
            cols.call_type = Some(idx);
            continue;
        }
        if cols.imei.is_none()
            && matches!(
                h.as_str(),
                "imei"
                    | "handset imei"
                    | "device imei"
                    | "imei no"
                    | "imei number"
                    | "calling imei"
                    | "a party imei"
            )
        {
            cols.imei = Some(idx);
            continue;
        }
        if cols.imsi.is_none()
            && matches!(
                h.as_str(),
                "imsi" | "imsi no" | "imsi number" | "calling imsi" | "a party imsi"
            )
        {
            cols.imsi = Some(idx);
            continue;
        }
        if cols.cell_id.is_none()
            && matches!(
                h.as_str(),
                "first cell id"
                    | "cell id"
                    | "cgi"
                    | "first cgi"
                    | "cell tower id"
                    | "tower id"
                    | "lac cid"
                    | "first cell"
                    | "cellid"
                    | "site id"
                    | "calling cell id"
                    | "originating cell id"
                    | "first cell global id"
            )
        {
            cols.cell_id = Some(idx);
            continue;
        }
        if cols.tower_location.is_none()
            && matches!(
                h.as_str(),
                "tower location"
                    | "site name"
                    | "location"
                    | "cell location"
                    | "tower address"
                    | "site address"
                    | "cell name"
                    | "area"
                    | "tower name"
            )
        {
            cols.tower_location = Some(idx);
            continue;
        }
        if cols.operator.is_none()
            && matches!(
                h.as_str(),
                "operator" | "tsp" | "service provider" | "network" | "carrier"
            )
        {
            cols.operator = Some(idx);
        }
    }

    if let Some(st_idx) = start_time_candidate {
        if cols.date.is_some() && cols.time.is_none() {
            cols.time = Some(st_idx);
        } else if cols.datetime.is_none() {
            cols.datetime = Some(st_idx);
        }
    }

    cols
}

struct CdrParseState {
    cols: Option<CdrColumns>,
    detected_header_row: Option<i32>,
    file_operator: Option<String>,
    preamble: Vec<NumberedRow>,
    records: Vec<ParsedCdrRow>,
    seen: HashSet<CdrDedupKey>,
    rows_read: i32,
    rows_duplicate: i32,
    rejected_rows: Vec<RejectedRowInfo>,
    warnings: Vec<String>,
    imei_warning_count: usize,
    missing_col_mode: Option<String>,
}

impl CdrParseState {
    fn new() -> Self {
        Self {
            cols: None,
            detected_header_row: None,
            file_operator: None,
            preamble: Vec::new(),
            records: Vec::new(),
            seen: HashSet::new(),
            rows_read: 0,
            rows_duplicate: 0,
            rejected_rows: Vec::new(),
            warnings: Vec::new(),
            imei_warning_count: 0,
            missing_col_mode: None,
        }
    }

    fn process_slice(&mut self, row_number: i32, cells: &[&str]) {
        if cells.iter().all(|c| c.trim().is_empty()) {
            return;
        }

        if self.cols.is_none() && self.missing_col_mode.is_none() {
            let owned: Vec<String> = cells.iter().map(|s| (*s).to_string()).collect();
            let candidate = map_cdr_header(&owned);
            if candidate.has_required() {
                self.cols = Some(candidate);
                self.detected_header_row = Some(row_number);
                if self.preamble.len() > 0 {
                    self.warnings.push(format!(
                        "Skipped {} metadata row(s) before CDR header at row {}",
                        self.preamble.len(),
                        row_number
                    ));
                }
                return;
            }

            if self.file_operator.is_none() {
                let joined = owned.join(" ");
                if let Some(op) = sniff_telecom_operator(&joined) {
                    self.file_operator = Some(op);
                }
            }

            self.preamble.push(NumberedRow {
                row_number,
                cells: owned,
            });

            // After scanning 40 preamble rows without a complete header, detect best partial header or reject
            if self.preamble.len() >= 40 {
                self.resolve_missing_header_from_preamble();
            }
            return;
        }

        if let Some(reason) = self.missing_col_mode.clone() {
            self.rows_read += 1;
            let excerpt = truncate_excerpt(&cells.join(" | "), 280);
            self.rejected_rows.push(RejectedRowInfo {
                row_number,
                raw_excerpt: excerpt,
                reason,
            });
            return;
        }

        self.parse_data_row(row_number, cells);
    }

    fn parse_data_row(&mut self, row_number: i32, cells: &[&str]) {
        let cols = self.cols.as_ref().expect("header resolved");
        self.rows_read += 1;

        let cell_at = |idx: Option<usize>| -> &str {
            idx.and_then(|i| cells.get(i).copied()).unwrap_or("").trim()
        };

        let raw_calling = cell_at(cols.calling);
        let raw_called = cell_at(cols.called);

        let calling = match normalize_indian_phone(raw_calling) {
            Some(p) => p,
            None => {
                self.reject_slice(row_number, cells, "Missing or invalid calling party number");
                return;
            }
        };

        let called = match normalize_indian_phone(raw_called) {
            Some(p) => p,
            None => {
                self.reject_slice(row_number, cells, "Missing or invalid called party number");
                return;
            }
        };

        let call_timestamp = if let Some(dt_idx) = cols.datetime {
            let dt_str = cell_at(Some(dt_idx));
            parse_indian_timestamp(dt_str)
        } else {
            let d_str = cell_at(cols.date);
            let t_str = cell_at(cols.time);
            parse_indian_date_and_time(d_str, t_str)
        };

        let Some(call_timestamp) = call_timestamp else {
            self.reject_slice(
                row_number,
                cells,
                "Malformed or missing call date/timestamp",
            );
            return;
        };

        let duration_seconds = if let Some(dur_idx) = cols.duration {
            let dur_raw = cell_at(Some(dur_idx));
            if dur_raw.is_empty() {
                0
            } else {
                match parse_duration_seconds(dur_raw) {
                    Ok(v) => v,
                    Err(reason) => {
                        self.reject_slice(row_number, cells, &reason);
                        return;
                    }
                }
            }
        } else {
            0
        };

        let call_type = normalize_call_type(cell_at(cols.call_type)).to_string();

        let imei_raw = cell_at(cols.imei);
        let imei = if imei_raw.is_empty()
            || matches!(
                imei_raw.to_ascii_lowercase().as_str(),
                "-" | "n/a" | "na" | "null"
            ) {
            None
        } else if let Some(norm) = normalize_imei(imei_raw) {
            if let Some(w) = norm.warning {
                self.imei_warning_count += 1;
                if self.imei_warning_count <= 5 {
                    self.warnings.push(format!("Row {row_number}: {w}"));
                }
            }
            Some(norm.imei)
        } else {
            self.imei_warning_count += 1;
            if self.imei_warning_count <= 5 {
                self.warnings.push(format!(
                    "Row {row_number}: ignored invalid IMEI value '{}'",
                    truncate_excerpt(imei_raw, 32)
                ));
            }
            None
        };

        let imsi_raw = cell_at(cols.imsi);
        let (imsi, imsi_operator) = if imsi_raw.is_empty()
            || matches!(
                imsi_raw.to_ascii_lowercase().as_str(),
                "-" | "n/a" | "na" | "null"
            ) {
            (None, None)
        } else if let Some(norm) = normalize_imsi(imsi_raw) {
            (Some(norm.imsi), norm.derived_operator.map(str::to_string))
        } else {
            (None, None)
        };

        let cell_id = normalize_cell_id(cell_at(cols.cell_id));

        let tower_raw = cell_at(cols.tower_location);
        let tower_location = if tower_raw.is_empty()
            || matches!(
                tower_raw.to_ascii_lowercase().as_str(),
                "-" | "n/a" | "na" | "null"
            ) {
            None
        } else {
            Some(tower_raw.to_string())
        };

        let op_raw = cell_at(cols.operator);
        let operator = if !op_raw.is_empty()
            && !matches!(
                op_raw.to_ascii_lowercase().as_str(),
                "-" | "n/a" | "na" | "null"
            ) {
            Some(op_raw.to_string())
        } else if let Some(ref fop) = self.file_operator {
            Some(fop.clone())
        } else {
            imsi_operator
        };

        let dedup_key = CdrDedupKey {
            calling: calling.normalized.clone(),
            called: called.normalized.clone(),
            ts_secs: call_timestamp.timestamp(),
            duration: duration_seconds,
            call_type: call_type.clone(),
            imei: imei.clone(),
            cell_id: cell_id.clone(),
        };

        let is_duplicate = !self.seen.insert(dedup_key);
        if is_duplicate {
            self.rows_duplicate += 1;
        }

        self.records.push(ParsedCdrRow {
            source_row_number: row_number,
            calling_number: calling.normalized,
            called_number: called.normalized,
            call_timestamp,
            duration_seconds,
            call_type,
            imei,
            imsi,
            cell_id,
            tower_location,
            operator,
            raw_calling_number: calling.raw,
            raw_called_number: called.raw,
            is_duplicate,
        });
    }

    fn reject_slice(&mut self, row_number: i32, cells: &[&str], reason: &str) {
        self.rejected_rows.push(RejectedRowInfo {
            row_number,
            raw_excerpt: truncate_excerpt(&cells.join(" | "), 280),
            reason: reason.to_string(),
        });
    }

    fn resolve_missing_header_from_preamble(&mut self) {
        // Find if any preamble row partially matched CDR headers (missing required columns)
        let mut best_idx: Option<usize> = None;
        let mut best_score: usize = 0;
        let mut best_missing: Vec<&'static str> = Vec::new();

        for (i, row) in self.preamble.iter().enumerate() {
            let mapped = map_cdr_header(&row.cells);
            let score = mapped.matched_count();
            if score > best_score {
                best_score = score;
                best_idx = Some(i);
                best_missing = mapped.missing_required_names();
            }
        }

        let reason = if let Some(hdr_idx) = best_idx {
            let hdr_row_num = self.preamble[hdr_idx].row_number;
            let msg = format!(
                "CDR header at row {} is missing required column(s): {}",
                hdr_row_num,
                best_missing.join(", ")
            );
            self.warnings.push(msg.clone());
            // Reject all data rows that appeared after that partial header in the preamble
            let trailing: Vec<NumberedRow> = self.preamble.drain((hdr_idx + 1)..).collect();
            if trailing.is_empty() {
                let hdr_row = self.preamble[hdr_idx].clone();
                self.rows_read += 1;
                self.rejected_rows.push(RejectedRowInfo {
                    row_number: hdr_row.row_number,
                    raw_excerpt: row_excerpt(&hdr_row.cells),
                    reason: msg.clone(),
                });
            } else {
                for r in trailing {
                    self.rows_read += 1;
                    self.rejected_rows.push(RejectedRowInfo {
                        row_number: r.row_number,
                        raw_excerpt: row_excerpt(&r.cells),
                        reason: msg.clone(),
                    });
                }
            }
            msg
        } else {
            let msg = "Unexpected CDR headers: could not detect required columns (calling_number, called_number, call_date/call_timestamp)".to_string();
            self.warnings.push(msg.clone());
            if let Some(first) = self.preamble.first() {
                self.rows_read += 1;
                self.rejected_rows.push(RejectedRowInfo {
                    row_number: first.row_number,
                    raw_excerpt: row_excerpt(&first.cells),
                    reason: msg.clone(),
                });
            }
            msg
        };

        self.missing_col_mode = Some(reason);
    }

    fn finish(mut self) -> CdrParseOutput {
        if self.cols.is_none() && self.missing_col_mode.is_none() && !self.preamble.is_empty() {
            self.resolve_missing_header_from_preamble();
        }
        if self.imei_warning_count > 5 {
            self.warnings.push(format!(
                "Additional {} row(s) had IMEI Luhn/format warnings",
                self.imei_warning_count - 5
            ));
        }
        if self.rows_duplicate > 0 {
            self.warnings.push(format!(
                "Detected {} duplicate CDR row(s) within file (flagged with is_duplicate=true)",
                self.rows_duplicate
            ));
        }
        CdrParseOutput {
            records: self.records,
            rows_read: self.rows_read,
            rows_duplicate: self.rows_duplicate,
            rejected_rows: self.rejected_rows,
            warnings: self.warnings,
            detected_header_row: self.detected_header_row,
        }
    }
}

/// Parse a CDR file (CSV, XLSX, or XLS) strictly read-only.
pub fn parse_cdr_file(path: &Path) -> AppResult<CdrParseOutput> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let mut state = CdrParseState::new();

    if matches!(ext.as_str(), "csv" | "txt" | "tsv") {
        stream_csv_rows(path, |row_number, record| {
            let mut cell_buf: Vec<&str> = Vec::with_capacity(record.len());
            for (idx, field) in record.iter().enumerate() {
                if idx == 0 && row_number == 1 {
                    cell_buf.push(field.trim_start_matches('\u{feff}'));
                } else {
                    cell_buf.push(field);
                }
            }
            state.process_slice(row_number, &cell_buf);
            Ok(())
        })?;
    } else {
        let rows = read_tabular_rows(path)?;
        let mut cell_buf: Vec<&str> = Vec::with_capacity(16);
        for row in &rows {
            if is_blank_row(&row.cells) {
                continue;
            }
            cell_buf.clear();
            for c in &row.cells {
                cell_buf.push(c.as_str());
            }
            state.process_slice(row.row_number, &cell_buf);
        }
    }

    Ok(state.finish())
}
