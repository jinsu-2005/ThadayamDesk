//! DoT Revised IPDR (16.11.2021) Parser (FR-5.2).
//!
//! Supports IPv4 without NAT, IPv4 with CGNAT/NAT, IPv6 without NAT, and IPv6
//! with NAT across CSV, XLSX, and XLS inputs with metadata-row skipping,
//! exact 1-based `source_row_number` provenance, duplicate flagging, and zero
//! silent drops.

use crate::contracts::RejectedRowInfo;
use crate::error::AppResult;
use crate::parsers::normalizers::{
    classify_nat_type, normalize_cell_id, normalize_imei, normalize_indian_phone, normalize_ip,
    parse_data_volume_bytes, parse_indian_date_and_time, parse_indian_timestamp, truncate_excerpt,
};
use crate::parsers::tabular::{
    canonical_header, is_blank_row, read_tabular_rows, row_excerpt, NumberedRow,
};
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ParsedIpdrRow {
    pub source_row_number: i32,
    pub subscriber_number: Option<String>,
    pub source_ip: String,
    pub source_port: Option<i32>,
    pub destination_ip: String,
    pub destination_port: Option<i32>,
    pub public_ip: Option<String>,
    pub public_port: Option<i32>,
    pub nat_type: Option<String>,
    pub session_start: DateTime<Utc>,
    pub session_end: Option<DateTime<Utc>>,
    pub data_volume_bytes: Option<i64>,
    pub imei: Option<String>,
    pub cell_id: Option<String>,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct IpdrParseOutput {
    pub records: Vec<ParsedIpdrRow>,
    pub rows_read: i32,
    pub rows_duplicate: i32,
    pub rejected_rows: Vec<RejectedRowInfo>,
    pub warnings: Vec<String>,
    pub detected_header_row: Option<i32>,
}

#[derive(Debug, Clone, Default)]
struct IpdrColumns {
    subscriber: Option<usize>,
    source_ip: Option<usize>,
    source_port: Option<usize>,
    public_ip: Option<usize>,
    public_port: Option<usize>,
    destination_ip: Option<usize>,
    destination_port: Option<usize>,
    nat_type: Option<usize>,
    session_start: Option<usize>,
    start_date: Option<usize>,
    start_time: Option<usize>,
    session_end: Option<usize>,
    end_date: Option<usize>,
    end_time: Option<usize>,
    data_volume: Option<usize>,
    data_volume_header: Option<String>,
    uplink_volume: Option<usize>,
    uplink_header: Option<String>,
    downlink_volume: Option<usize>,
    downlink_header: Option<String>,
    imei: Option<usize>,
    cell_id: Option<usize>,
}

impl IpdrColumns {
    fn has_required(&self) -> bool {
        self.source_ip.is_some()
            && self.destination_ip.is_some()
            && (self.session_start.is_some() || self.start_date.is_some())
    }

    fn missing_required_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.source_ip.is_none() {
            missing.push("source_ip");
        }
        if self.destination_ip.is_none() {
            missing.push("destination_ip");
        }
        if self.session_start.is_none() && self.start_date.is_none() {
            missing.push("session_start");
        }
        missing
    }

    fn matched_count(&self) -> usize {
        [
            self.subscriber,
            self.source_ip,
            self.source_port,
            self.public_ip,
            self.public_port,
            self.destination_ip,
            self.destination_port,
            self.session_start,
            self.start_date,
            self.session_end,
            self.data_volume,
            self.imei,
            self.cell_id,
        ]
        .into_iter()
        .flatten()
        .count()
    }
}

#[derive(Hash, PartialEq, Eq)]
struct IpdrDedupKey {
    subscriber: Option<String>,
    source_ip: String,
    source_port: Option<i32>,
    public_ip: Option<String>,
    public_port: Option<i32>,
    dest_ip: String,
    dest_port: Option<i32>,
    start_secs: i64,
}

fn map_ipdr_header(cells: &[String]) -> IpdrColumns {
    let mut cols = IpdrColumns::default();
    let mut start_time_candidate: Option<usize> = None;
    let mut end_time_candidate: Option<usize> = None;

    for (idx, raw) in cells.iter().enumerate() {
        let h = canonical_header(raw);
        if h.is_empty() {
            continue;
        }
        if cols.subscriber.is_none()
            && matches!(
                h.as_str(),
                "subscriber"
                    | "subscriber id"
                    | "subscriber number"
                    | "subscriber msisdn"
                    | "msisdn"
                    | "mobile number"
                    | "mobile no"
                    | "user id"
                    | "landline msisdn"
                    | "phone number"
                    | "calling number"
                    | "customer id"
            )
        {
            cols.subscriber = Some(idx);
            continue;
        }
        if cols.source_ip.is_none()
            && matches!(
                h.as_str(),
                "private ip"
                    | "private ip address"
                    | "source ip"
                    | "source ip address"
                    | "src ip"
                    | "internal ip"
                    | "subscriber ip"
                    | "landline mobile ip"
                    | "client ip"
                    | "local ip"
                    | "ip address"
            )
        {
            cols.source_ip = Some(idx);
            continue;
        }
        if cols.source_port.is_none()
            && matches!(
                h.as_str(),
                "source port"
                    | "private port"
                    | "src port"
                    | "internal port"
                    | "client port"
                    | "local port"
            )
        {
            cols.source_port = Some(idx);
            continue;
        }
        if cols.public_ip.is_none()
            && matches!(
                h.as_str(),
                "public ip"
                    | "public ip address"
                    | "nat ip"
                    | "public nat ip"
                    | "translated ip"
                    | "post nat ip"
                    | "nat source ip"
                    | "external ip"
                    | "cgnat ip"
            )
        {
            cols.public_ip = Some(idx);
            continue;
        }
        if cols.public_port.is_none()
            && matches!(
                h.as_str(),
                "public port"
                    | "nat port"
                    | "public nat port"
                    | "translated port"
                    | "post nat port"
                    | "nat source port"
                    | "external port"
            )
        {
            cols.public_port = Some(idx);
            continue;
        }
        if cols.destination_ip.is_none()
            && matches!(
                h.as_str(),
                "destination ip"
                    | "destination ip address"
                    | "dest ip"
                    | "dst ip"
                    | "remote ip"
                    | "server ip"
                    | "target ip"
            )
        {
            cols.destination_ip = Some(idx);
            continue;
        }
        if cols.destination_port.is_none()
            && matches!(
                h.as_str(),
                "destination port"
                    | "dest port"
                    | "dst port"
                    | "remote port"
                    | "server port"
                    | "target port"
            )
        {
            cols.destination_port = Some(idx);
            continue;
        }
        if cols.nat_type.is_none()
            && matches!(h.as_str(), "nat type" | "ip version" | "session type")
        {
            cols.nat_type = Some(idx);
            continue;
        }
        if cols.session_start.is_none()
            && matches!(
                h.as_str(),
                "session start"
                    | "session start time"
                    | "session start datetime"
                    | "start date time"
                    | "start date and time"
                    | "start datetime"
                    | "login time"
                    | "connection start"
                    | "timestamp"
            )
        {
            cols.session_start = Some(idx);
            continue;
        }
        if cols.start_date.is_none()
            && matches!(h.as_str(), "start date" | "session start date" | "date")
        {
            cols.start_date = Some(idx);
            continue;
        }
        if start_time_candidate.is_none() && matches!(h.as_str(), "start time" | "time") {
            start_time_candidate = Some(idx);
            continue;
        }
        if cols.session_end.is_none()
            && matches!(
                h.as_str(),
                "session end"
                    | "session end time"
                    | "session end datetime"
                    | "end date time"
                    | "end date and time"
                    | "end datetime"
                    | "logout time"
                    | "connection end"
            )
        {
            cols.session_end = Some(idx);
            continue;
        }
        if cols.end_date.is_none() && matches!(h.as_str(), "end date" | "session end date") {
            cols.end_date = Some(idx);
            continue;
        }
        if end_time_candidate.is_none() && matches!(h.as_str(), "end time") {
            end_time_candidate = Some(idx);
            continue;
        }
        if cols.data_volume.is_none()
            && (h.contains("data volume")
                || matches!(
                    h.as_str(),
                    "volume"
                        | "total volume"
                        | "total bytes"
                        | "bytes"
                        | "volume bytes"
                        | "volume kb"
                        | "volume mb"
                        | "total data"
                ))
        {
            cols.data_volume = Some(idx);
            cols.data_volume_header = Some(raw.clone());
            continue;
        }
        if cols.uplink_volume.is_none() && (h.contains("uplink") || h.contains("upload")) {
            cols.uplink_volume = Some(idx);
            cols.uplink_header = Some(raw.clone());
            continue;
        }
        if cols.downlink_volume.is_none() && (h.contains("downlink") || h.contains("download")) {
            cols.downlink_volume = Some(idx);
            cols.downlink_header = Some(raw.clone());
            continue;
        }
        if cols.imei.is_none()
            && matches!(
                h.as_str(),
                "imei" | "handset imei" | "device imei" | "imei no"
            )
        {
            cols.imei = Some(idx);
            continue;
        }
        if cols.cell_id.is_none()
            && matches!(
                h.as_str(),
                "cell id"
                    | "first cell id"
                    | "cgi"
                    | "first cgi"
                    | "tower id"
                    | "cell tower id"
                    | "location id"
            )
        {
            cols.cell_id = Some(idx);
        }
    }

    if let Some(st) = start_time_candidate {
        if cols.start_date.is_some() {
            cols.start_time = Some(st);
        } else if cols.session_start.is_none() {
            cols.session_start = Some(st);
        }
    }
    if let Some(et) = end_time_candidate {
        if cols.end_date.is_some() {
            cols.end_time = Some(et);
        } else if cols.session_end.is_none() {
            cols.session_end = Some(et);
        }
    }

    cols
}

fn parse_port(raw: &str, label: &str) -> Result<Option<i32>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "-" | "n/a" | "na" | "null"
        )
    {
        return Ok(None);
    }
    let val = trimmed
        .parse::<i32>()
        .map_err(|_| format!("Invalid {label} '{trimmed}'"))?;
    if !(0..=65535).contains(&val) {
        return Err(format!(
            "Out-of-range {label} '{trimmed}' (must be 0..=65535)"
        ));
    }
    Ok(Some(val))
}

fn normalize_explicit_nat_type(raw: &str) -> Option<&'static str> {
    let u = raw.trim().to_ascii_uppercase().replace([' ', '-'], "_");
    match u.as_str() {
        "IPV4_NO_NAT" | "IPV4_NONAT" | "V4_NO_NAT" => Some("IPV4_NO_NAT"),
        "IPV4_CGNAT" | "IPV4_NAT" | "CGNAT" | "V4_CGNAT" => Some("IPV4_CGNAT"),
        "IPV6_NO_NAT" | "IPV6_NONAT" | "V6_NO_NAT" => Some("IPV6_NO_NAT"),
        "IPV6_NAT" | "IPV6_CGNAT" | "V6_NAT" => Some("IPV6_NAT"),
        _ => None,
    }
}

/// Parse an IPDR file (CSV, XLSX, or XLS) strictly read-only.
pub fn parse_ipdr_file(path: &Path) -> AppResult<IpdrParseOutput> {
    let rows = read_tabular_rows(path)?;
    let mut warnings: Vec<String> = Vec::new();
    let mut rejected_rows: Vec<RejectedRowInfo> = Vec::new();
    let mut records: Vec<ParsedIpdrRow> = Vec::new();
    let mut seen: HashSet<IpdrDedupKey> = HashSet::new();

    // Detect header row within first 40 non-blank rows
    let mut header_pos: Option<usize> = None;
    let mut cols = IpdrColumns::default();
    let mut best_partial: Option<(usize, usize, Vec<&'static str>)> = None;
    let mut scanned = 0usize;

    for (idx, row) in rows.iter().enumerate() {
        if is_blank_row(&row.cells) {
            continue;
        }
        scanned += 1;
        let candidate = map_ipdr_header(&row.cells);
        if candidate.has_required() {
            header_pos = Some(idx);
            cols = candidate;
            break;
        }
        let score = candidate.matched_count();
        if score > best_partial.as_ref().map(|b| b.1).unwrap_or(0) {
            best_partial = Some((idx, score, candidate.missing_required_names()));
        }
        if scanned >= 40 {
            break;
        }
    }

    let Some(hdr_idx) = header_pos else {
        let mut rows_read = 0i32;
        if let Some((partial_idx, _score, missing)) = best_partial.filter(|(_, s, _)| *s >= 1) {
            let reason = format!(
                "IPDR header at row {} is missing required column(s): {}",
                rows[partial_idx].row_number,
                missing.join(", ")
            );
            warnings.push(reason.clone());
            let mut pushed_any = false;
            for r in rows.iter().skip(partial_idx + 1) {
                if is_blank_row(&r.cells) {
                    continue;
                }
                rows_read += 1;
                pushed_any = true;
                rejected_rows.push(RejectedRowInfo {
                    row_number: r.row_number,
                    raw_excerpt: row_excerpt(&r.cells),
                    reason: reason.clone(),
                });
            }
            if !pushed_any {
                rows_read = 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: rows[partial_idx].row_number,
                    raw_excerpt: row_excerpt(&rows[partial_idx].cells),
                    reason,
                });
            }
        } else if let Some(first) = rows.iter().find(|r| !is_blank_row(&r.cells)) {
            let reason = "Unexpected IPDR headers: could not detect source_ip, destination_ip, and session_start".to_string();
            warnings.push(reason.clone());
            rows_read = 1;
            rejected_rows.push(RejectedRowInfo {
                row_number: first.row_number,
                raw_excerpt: row_excerpt(&first.cells),
                reason,
            });
        }
        return Ok(IpdrParseOutput {
            records,
            rows_read,
            rows_duplicate: 0,
            rejected_rows,
            warnings,
            detected_header_row: None,
        });
    };

    let detected_header_row = rows[hdr_idx].row_number;
    let skipped_meta: usize = rows[..hdr_idx]
        .iter()
        .filter(|r| !is_blank_row(&r.cells))
        .count();
    if skipped_meta > 0 {
        warnings.push(format!(
            "Skipped {skipped_meta} metadata row(s) before IPDR header at row {detected_header_row}"
        ));
    }

    let mut rows_read = 0i32;
    let mut rows_duplicate = 0i32;

    for row in rows.iter().skip(hdr_idx + 1) {
        if is_blank_row(&row.cells) {
            continue;
        }
        rows_read += 1;
        if let Err(reason) = parse_ipdr_data_row(
            row,
            &cols,
            &mut records,
            &mut seen,
            &mut rows_duplicate,
            &mut warnings,
        ) {
            rejected_rows.push(RejectedRowInfo {
                row_number: row.row_number,
                raw_excerpt: row_excerpt(&row.cells),
                reason,
            });
        }
    }

    if rows_duplicate > 0 {
        warnings.push(format!(
            "Detected {rows_duplicate} duplicate IPDR row(s) within file (flagged with is_duplicate=true)"
        ));
    }

    Ok(IpdrParseOutput {
        records,
        rows_read,
        rows_duplicate,
        rejected_rows,
        warnings,
        detected_header_row: Some(detected_header_row),
    })
}

fn parse_ipdr_data_row(
    row: &NumberedRow,
    cols: &IpdrColumns,
    records: &mut Vec<ParsedIpdrRow>,
    seen: &mut HashSet<IpdrDedupKey>,
    rows_duplicate: &mut i32,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let cell_at = |idx: Option<usize>| -> &str {
        idx.and_then(|i| row.cells.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    };

    let src_raw = cell_at(cols.source_ip);
    let source_ip = normalize_ip(src_raw).ok_or_else(|| {
        format!(
            "Invalid or missing source IP '{}'",
            truncate_excerpt(src_raw, 48)
        )
    })?;

    let dst_raw = cell_at(cols.destination_ip);
    let destination_ip = normalize_ip(dst_raw).ok_or_else(|| {
        format!(
            "Invalid or missing destination IP '{}'",
            truncate_excerpt(dst_raw, 48)
        )
    })?;

    let pub_raw = cell_at(cols.public_ip);
    let public_ip = if pub_raw.is_empty()
        || matches!(
            pub_raw.to_ascii_lowercase().as_str(),
            "-" | "n/a" | "na" | "null"
        ) {
        None
    } else {
        Some(
            normalize_ip(pub_raw).ok_or_else(|| {
                format!("Invalid public/NAT IP '{}'", truncate_excerpt(pub_raw, 48))
            })?,
        )
    };

    let source_port = parse_port(cell_at(cols.source_port), "source_port")?;
    let destination_port = parse_port(cell_at(cols.destination_port), "destination_port")?;
    let public_port = parse_port(cell_at(cols.public_port), "public_port")?;

    let session_start = if let Some(idx) = cols.session_start {
        parse_indian_timestamp(cell_at(Some(idx)))
    } else {
        parse_indian_date_and_time(cell_at(cols.start_date), cell_at(cols.start_time))
    }
    .ok_or_else(|| "Malformed or missing IPDR session_start timestamp".to_string())?;

    let end_raw = if let Some(idx) = cols.session_end {
        cell_at(Some(idx)).to_string()
    } else if cols.end_date.is_some() {
        format!("{} {}", cell_at(cols.end_date), cell_at(cols.end_time))
            .trim()
            .to_string()
    } else {
        String::new()
    };

    let session_end = if end_raw.is_empty()
        || matches!(
            end_raw.to_ascii_lowercase().as_str(),
            "-" | "n/a" | "na" | "null"
        ) {
        None
    } else {
        let parsed = if cols.session_end.is_some() {
            parse_indian_timestamp(&end_raw)
        } else {
            parse_indian_date_and_time(cell_at(cols.end_date), cell_at(cols.end_time))
        }
        .ok_or_else(|| format!("Malformed IPDR session_end timestamp '{end_raw}'"))?;
        if parsed < session_start {
            warnings.push(format!(
                "Row {}: IPDR session_end precedes session_start",
                row.row_number
            ));
        }
        Some(parsed)
    };

    let data_volume_bytes = if let Some(idx) = cols.data_volume {
        parse_data_volume_bytes(cell_at(Some(idx)), cols.data_volume_header.as_deref())?
    } else if cols.uplink_volume.is_some() || cols.downlink_volume.is_some() {
        let up =
            parse_data_volume_bytes(cell_at(cols.uplink_volume), cols.uplink_header.as_deref())?;
        let down = parse_data_volume_bytes(
            cell_at(cols.downlink_volume),
            cols.downlink_header.as_deref(),
        )?;
        match (up, down) {
            (Some(u), Some(d)) => Some(u + d),
            (Some(u), None) => Some(u),
            (None, Some(d)) => Some(d),
            (None, None) => None,
        }
    } else {
        None
    };

    let subscriber_number = normalize_indian_phone(cell_at(cols.subscriber)).map(|p| p.normalized);

    let imei_raw = cell_at(cols.imei);
    let imei = if imei_raw.is_empty()
        || matches!(
            imei_raw.to_ascii_lowercase().as_str(),
            "-" | "n/a" | "na" | "null"
        ) {
        None
    } else {
        normalize_imei(imei_raw).map(|n| n.imei)
    };

    let cell_id = normalize_cell_id(cell_at(cols.cell_id));

    let explicit_nat = normalize_explicit_nat_type(cell_at(cols.nat_type));
    let nat_type = explicit_nat
        .or_else(|| classify_nat_type(&source_ip, public_ip.as_deref()))
        .map(str::to_string);

    let key = IpdrDedupKey {
        subscriber: subscriber_number.clone(),
        source_ip: source_ip.clone(),
        source_port,
        public_ip: public_ip.clone(),
        public_port,
        dest_ip: destination_ip.clone(),
        dest_port: destination_port,
        start_secs: session_start.timestamp(),
    };
    let is_duplicate = !seen.insert(key);
    if is_duplicate {
        *rows_duplicate += 1;
    }

    records.push(ParsedIpdrRow {
        source_row_number: row.row_number,
        subscriber_number,
        source_ip,
        source_port,
        destination_ip,
        destination_port,
        public_ip,
        public_port,
        nat_type,
        session_start,
        session_end,
        data_volume_bytes,
        imei,
        cell_id,
        is_duplicate,
    });
    Ok(())
}
