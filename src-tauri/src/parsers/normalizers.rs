//! Telecom, identifier, timestamp, and Indian currency normalizers.
//!
//! All normalization is 100% deterministic. Raw source strings are always
//! preserved alongside normalized forms, and fields absent from source files
//! are NEVER invented.

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use std::net::IpAddr;
use std::str::FromStr;

/// IST fixed offset (+05:30) used as default timezone when telecom/bank logs omit timezone info.
pub fn ist_offset() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("valid +05:30 offset")
}

/// Classification of a normalized phone / telecom party identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneKind {
    IndianMobile,
    Landline,
    Shortcode,
    International,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedPhone {
    pub normalized: String,
    pub raw: String,
    pub kind: PhoneKind,
}

/// Normalize an Indian MSISDN to 10-digit `[6-9]\d{9}` while preserving
/// landlines, shortcodes, SMS alphanumeric sender IDs, and international
/// numbers cleanly without corruption.
pub fn normalize_indian_phone(raw: &str) -> Option<NormalizedPhone> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "-" | "--" | "n/a" | "na" | "null" | "none" | "unknown"
    ) {
        return None;
    }

    // Handle Excel float formatting artifact like "9840112233.0"
    let cleaned_raw = strip_trailing_dot_zero(trimmed);

    // Preserve SMS alphanumeric sender IDs (e.g. "VM-HDFCBK", "JD-JIOINF", "AD-SBIUPI")
    if cleaned_raw.chars().any(|c| c.is_ascii_alphabetic()) {
        let alnum_clean: String = cleaned_raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let letter_count = alnum_clean
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .count();
        if letter_count >= 2 && alnum_clean.len() >= 3 && alnum_clean.len() <= 20 {
            return Some(NormalizedPhone {
                normalized: alnum_clean.to_ascii_uppercase(),
                raw: trimmed.to_string(),
                kind: PhoneKind::Shortcode,
            });
        }
        return None;
    }

    let has_plus = cleaned_raw.starts_with('+');
    let digits: String = cleaned_raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 3 {
        return None;
    }

    // 1. Indian mobile: 10-digit [6-9]\d{9}
    if !has_plus && digits.len() == 10 && is_indian_mobile_start(&digits) {
        return Some(NormalizedPhone {
            normalized: digits,
            raw: trimmed.to_string(),
            kind: PhoneKind::IndianMobile,
        });
    }

    // 2. Leading 0 + 10-digit Indian mobile (11 digits)
    if !has_plus
        && digits.len() == 11
        && digits.starts_with('0')
        && is_indian_mobile_start(&digits[1..])
    {
        return Some(NormalizedPhone {
            normalized: digits[1..].to_string(),
            raw: trimmed.to_string(),
            kind: PhoneKind::IndianMobile,
        });
    }

    // 3. +91 or 91 + 10-digit Indian mobile (12 digits)
    if digits.len() == 12 && digits.starts_with("91") && is_indian_mobile_start(&digits[2..]) {
        return Some(NormalizedPhone {
            normalized: digits[2..].to_string(),
            raw: trimmed.to_string(),
            kind: PhoneKind::IndianMobile,
        });
    }

    // 4. 0091 + 10-digit Indian mobile (14 digits)
    if digits.len() == 14 && digits.starts_with("0091") && is_indian_mobile_start(&digits[4..]) {
        return Some(NormalizedPhone {
            normalized: digits[4..].to_string(),
            raw: trimmed.to_string(),
            kind: PhoneKind::IndianMobile,
        });
    }

    // 5. Indian landline with +91 / 91 prefix (e.g. +91-44-28154321 -> 04428154321)
    if (has_plus || digits.starts_with("91"))
        && digits.starts_with("91")
        && (11..=13).contains(&digits.len())
    {
        let rest = &digits[2..];
        if !is_indian_mobile_start(rest) {
            let normalized = if rest.starts_with('0') {
                rest.to_string()
            } else {
                format!("0{rest}")
            };
            return Some(NormalizedPhone {
                normalized,
                raw: trimmed.to_string(),
                kind: PhoneKind::Landline,
            });
        }
    }

    // 6. Shortcodes (3 to 6 digits without + prefix, e.g. 1930, 100, 112, 56789)
    if !has_plus && (3..=6).contains(&digits.len()) {
        return Some(NormalizedPhone {
            normalized: digits,
            raw: trimmed.to_string(),
            kind: PhoneKind::Shortcode,
        });
    }

    // 7. Indian STD landline starting with 0 (e.g. 044-28154321, 0422-2345678)
    if !has_plus
        && digits.starts_with('0')
        && !digits.starts_with("00")
        && (10..=12).contains(&digits.len())
    {
        return Some(NormalizedPhone {
            normalized: digits,
            raw: trimmed.to_string(),
            kind: PhoneKind::Landline,
        });
    }

    // 8. Local 8-digit landline (e.g. 28154321)
    if !has_plus && digits.len() == 8 && matches!(digits.as_bytes()[0], b'2'..=b'5') {
        return Some(NormalizedPhone {
            normalized: digits,
            raw: trimmed.to_string(),
            kind: PhoneKind::Landline,
        });
    }

    // 9. International numbers (+<cc>... or 00<cc>...)
    if has_plus && digits.len() >= 7 {
        return Some(NormalizedPhone {
            normalized: format!("+{digits}"),
            raw: trimmed.to_string(),
            kind: PhoneKind::International,
        });
    }
    if digits.starts_with("00") && digits.len() >= 9 {
        return Some(NormalizedPhone {
            normalized: format!("+{}", &digits[2..]),
            raw: trimmed.to_string(),
            kind: PhoneKind::International,
        });
    }

    // 10. Other numeric identifier (preserve digits cleanly without corrupting)
    Some(NormalizedPhone {
        normalized: digits,
        raw: trimmed.to_string(),
        kind: PhoneKind::Other,
    })
}

pub fn normalize_phone_str(raw: &str) -> Option<String> {
    normalize_indian_phone(raw).map(|p| p.normalized)
}

fn is_indian_mobile_start(s: &str) -> bool {
    s.len() == 10 && matches!(s.as_bytes().first(), Some(b'6'..=b'9'))
}

fn strip_trailing_dot_zero(s: &str) -> &str {
    if let Some(prefix) = s.strip_suffix(".0") {
        if !prefix.is_empty()
            && prefix
                .chars()
                .all(|c| c.is_ascii_digit() || c == '+' || c == '-' || c == ' ')
        {
            return prefix;
        }
    }
    s
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImei {
    pub imei: String,
    pub tac: String,
    pub luhn_valid: Option<bool>,
    pub warning: Option<String>,
}

/// Extract 8-digit Type Allocation Code (TAC) from a valid 14- or 15-digit IMEI.
pub fn extract_imei_tac(imei: &str) -> Option<String> {
    if (imei.len() == 14 || imei.len() == 15) && imei.bytes().all(|b| b.is_ascii_digit()) {
        Some(imei[..8].to_string())
    } else {
        None
    }
}

/// Validate Luhn checksum on a 15-digit IMEI string.
pub fn is_valid_imei_luhn(imei: &str) -> bool {
    if imei.len() != 15 || !imei.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut sum: u32 = 0;
    for (idx, b) in imei.bytes().enumerate() {
        let mut d = (b - b'0') as u32;
        // IMEI Luhn doubles every second digit from the left (0-indexed odd positions: 1,3,5,7,9,11,13)
        if idx % 2 == 1 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    sum % 10 == 0
}

/// Compute the 15th Luhn check digit for a 14-digit IMEI body.
pub fn compute_imei_check_digit(imei14: &str) -> Option<char> {
    if imei14.len() != 14 || !imei14.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut sum: u32 = 0;
    for (idx, b) in imei14.bytes().enumerate() {
        let mut d = (b - b'0') as u32;
        if idx % 2 == 1 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    let check = (10 - (sum % 10)) % 10;
    char::from_digit(check, 10)
}

/// Normalize 14- or 15-digit IMEI with Luhn validation warning and 8-digit TAC extraction.
pub fn normalize_imei(raw: &str) -> Option<NormalizedImei> {
    let trimmed = strip_trailing_dot_zero(raw.trim());
    if trimmed.is_empty() {
        return None;
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 14 && digits.len() != 15 {
        return None;
    }
    // Reject placeholder all-zero IMEIs
    if digits.bytes().all(|b| b == b'0') {
        return None;
    }
    let tac = digits[..8].to_string();
    if digits.len() == 15 {
        let valid = is_valid_imei_luhn(&digits);
        let warning = if valid {
            None
        } else {
            Some(format!(
                "IMEI {digits} failed Luhn check-digit verification"
            ))
        };
        Some(NormalizedImei {
            imei: digits,
            tac,
            luhn_valid: Some(valid),
            warning,
        })
    } else {
        Some(NormalizedImei {
            imei: digits,
            tac,
            luhn_valid: None,
            warning: Some("14-digit IMEI without Luhn check digit".to_string()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImsi {
    pub imsi: String,
    pub mcc: String,
    pub mnc: String,
    pub derived_operator: Option<&'static str>,
}

/// Validate 15-digit IMSI and derive Indian telecom operator ONLY where strictly
/// derivable from DoT MCC 404/405 MNC allocation tables.
pub fn normalize_imsi(raw: &str) -> Option<NormalizedImsi> {
    let trimmed = strip_trailing_dot_zero(raw.trim());
    if trimmed.is_empty() {
        return None;
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 15 || digits.bytes().all(|b| b == b'0') {
        return None;
    }
    let mcc = digits[0..3].to_string();
    let (mnc, derived_operator) = derive_india_operator_from_imsi(&digits);
    Some(NormalizedImsi {
        imsi: digits,
        mcc,
        mnc,
        derived_operator,
    })
}

fn derive_india_operator_from_imsi(imsi: &str) -> (String, Option<&'static str>) {
    let mcc = &imsi[0..3];
    if mcc == "404" {
        let mnc2 = &imsi[3..5];
        let op = match mnc2 {
            // Airtel
            "02" | "03" | "10" | "16" | "31" | "40" | "45" | "49" | "70" | "90" | "92" | "93"
            | "94" | "95" | "96" | "97" | "98" => Some("Airtel"),
            // Vi (Vodafone Idea)
            "01" | "04" | "05" | "07" | "11" | "12" | "13" | "14" | "15" | "19" | "20" | "22"
            | "24" | "27" | "30" | "43" | "44" | "46" | "56" | "60" | "78" | "82" | "84" | "86"
            | "87" | "88" | "89" => Some("Vi"),
            // BSNL
            "34" | "38" | "51" | "53" | "54" | "55" | "57" | "58" | "59" | "62" | "64" | "66"
            | "71" | "72" | "73" | "74" | "75" | "76" | "77" | "80" | "81" => Some("BSNL"),
            // MTNL
            "68" | "69" => Some("MTNL"),
            _ => None,
        };
        return (mnc2.to_string(), op);
    }

    if mcc == "405" {
        let mnc3 = &imsi[3..6];
        let op3 = match mnc3 {
            // Reliance Jio (3-digit MNC allocations under MCC 405)
            "840" | "854" | "855" | "856" | "857" | "858" | "859" | "860" | "861" | "862"
            | "863" | "864" | "865" | "866" | "867" | "868" | "869" | "870" | "871" | "872"
            | "873" | "874" => Some("Jio"),
            // Vi 3-digit MNC allocations under MCC 405
            "750" | "751" | "752" | "753" | "754" | "755" | "756" | "799" | "845" | "846"
            | "848" | "849" | "850" | "851" | "852" | "853" => Some("Vi"),
            _ => None,
        };
        if op3.is_some() {
            return (mnc3.to_string(), op3);
        }
        let mnc2 = &imsi[3..5];
        let op2 = match mnc2 {
            "51" | "52" | "53" | "54" | "55" | "56" => Some("Airtel"),
            "66" | "67" | "70" => Some("Vi"),
            _ => None,
        };
        return (mnc2.to_string(), op2);
    }

    (imsi[3..5].to_string(), None)
}

/// Normalize SIM ICCID (18 to 22 digits).
pub fn normalize_iccid(raw: &str) -> Option<String> {
    let trimmed = strip_trailing_dot_zero(raw.trim());
    if trimmed.is_empty() {
        return None;
    }
    let without_filler = trimmed.trim_end_matches(['F', 'f']);
    let digits: String = without_filler
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    if (18..=22).contains(&digits.len()) {
        Some(digits)
    } else {
        None
    }
}

/// Normalize Cell ID / CGI (`404-40-LAC-CID`) cleanly.
pub fn normalize_cell_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "-" | "--" | "n/a" | "na" | "null" | "none") {
        return None;
    }

    let parts: Vec<&str> = trimmed
        .split(['-', '/', ':', '_', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();

    // 4-part CGI: MCC-MNC-LAC-CID
    if parts.len() == 4
        && parts[0].len() == 3
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && (2..=3).contains(&parts[1].len())
        && parts[1].bytes().all(|b| b.is_ascii_digit())
    {
        return Some(format!(
            "{}-{}-{}-{}",
            parts[0],
            parts[1],
            parts[2].to_ascii_uppercase(),
            parts[3].to_ascii_uppercase()
        ));
    }

    // 3-part CGI with concatenated MCC+MNC (e.g. 40440-12345-67890 or 405869-12345-67890)
    if parts.len() == 3
        && (parts[0].len() == 5 || parts[0].len() == 6)
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && (parts[0].starts_with("404") || parts[0].starts_with("405"))
    {
        return Some(format!(
            "{}-{}-{}-{}",
            &parts[0][0..3],
            &parts[0][3..],
            parts[1].to_ascii_uppercase(),
            parts[2].to_ascii_uppercase()
        ));
    }

    Some(trimmed.to_ascii_uppercase())
}

/// Convert an Excel serial date number (1900 date system, accounting for Lotus 1-2-3 leap bug)
/// interpreted in IST (+05:30) into `DateTime<Utc>`.
pub fn excel_serial_to_utc(serial: f64) -> Option<DateTime<Utc>> {
    if !serial.is_finite() || !(1.0..=100_000.0).contains(&serial) {
        return None;
    }
    let whole_days = serial.floor() as i64;
    let frac = serial - (whole_days as f64);
    let secs = (frac * 86_400.0).round() as i64;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30)?;
    let base_dt =
        epoch.and_hms_opt(0, 0, 0)? + Duration::days(whole_days) + Duration::seconds(secs);
    ist_offset()
        .from_local_datetime(&base_dt)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Flexible Indian timestamp parser supporting DD-MM-YYYY, DD/MM/YYYY, YYYY-MM-DD,
/// ISO 8601 / RFC 3339, DD-MMM-YYYY, compact 14-digit YYYYMMDDHHMMSS, and Excel serial dates.
/// Defaults to IST (+05:30) when timezone is absent.
pub fn parse_indian_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Normalize repeated internal spaces
    let normalized_ws = collapse_whitespace(trimmed);

    // 1. ISO 8601 / RFC 3339 with explicit timezone
    if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized_ws) {
        return Some(dt.with_timezone(&Utc));
    }
    for tz_fmt in [
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%d-%m-%Y %H:%M:%S %:z",
        "%d/%m/%Y %H:%M:%S %:z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&normalized_ws, tz_fmt) {
            return Some(dt.with_timezone(&Utc));
        }
    }

    // Strip trailing literal "IST" if present (since IST is our default offset anyway)
    let without_ist = normalized_ws
        .strip_suffix(" IST")
        .or_else(|| normalized_ws.strip_suffix(" ist"))
        .unwrap_or(&normalized_ws)
        .trim();

    // 2. Explicit naive date + time patterns (interpreted in IST +05:30)
    const DATETIME_FMTS: &[&str] = &[
        "%d-%m-%Y %H:%M:%S",
        "%d/%m/%Y %H:%M:%S",
        "%d.%m.%Y %H:%M:%S",
        "%d-%m-%Y %H:%M:%S%.f",
        "%d/%m/%Y %H:%M:%S%.f",
        "%d-%m-%Y %H:%M",
        "%d/%m/%Y %H:%M",
        "%d.%m.%Y %H:%M",
        "%d-%m-%Y %I:%M:%S %p",
        "%d/%m/%Y %I:%M:%S %p",
        "%d-%m-%Y %I:%M %p",
        "%d/%m/%Y %I:%M %p",
        "%Y-%m-%d %H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M",
        "%d-%b-%Y %H:%M:%S",
        "%d %b %Y %H:%M:%S",
        "%d/%b/%Y %H:%M:%S",
        "%d-%b-%Y %H:%M",
        "%d %b %Y %H:%M",
        "%d-%b-%y %H:%M:%S",
        "%d-%m-%y %H:%M:%S",
        "%d/%m/%y %H:%M:%S",
        "%d-%m-%y %H:%M",
        "%d/%m/%y %H:%M",
        "%Y%m%d%H%M%S",
    ];

    for fmt in DATETIME_FMTS {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(without_ist, fmt) {
            return ist_offset()
                .from_local_datetime(&ndt)
                .single()
                .map(|dt| dt.with_timezone(&Utc));
        }
    }

    // 3. Date-only formats (default time 00:00:00 IST)
    if let Some(date) = parse_indian_date_only(without_ist) {
        let ndt = date.and_hms_opt(0, 0, 0)?;
        return ist_offset()
            .from_local_datetime(&ndt)
            .single()
            .map(|dt| dt.with_timezone(&Utc));
    }

    // 4. Excel serial date number (e.g. "45976.6041666" or "45976")
    if let Ok(serial) = without_ist.parse::<f64>() {
        if (20_000.0..=80_000.0).contains(&serial) {
            return excel_serial_to_utc(serial);
        }
    }

    None
}

fn parse_indian_date_only(raw: &str) -> Option<NaiveDate> {
    const DATE_FMTS: &[&str] = &[
        "%d-%m-%Y", "%d/%m/%Y", "%d.%m.%Y", "%Y-%m-%d", "%Y/%m/%d", "%d-%b-%Y", "%d %b %Y",
        "%d/%b/%Y", "%d-%b-%y", "%d %b %y", "%d-%m-%y", "%d/%m/%y", "%Y%m%d",
    ];
    for fmt in DATE_FMTS {
        if let Ok(d) = NaiveDate::parse_from_str(raw, fmt) {
            return Some(d);
        }
    }
    None
}

fn parse_time_only(raw: &str) -> Option<NaiveTime> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    const TIME_FMTS: &[&str] = &[
        "%H:%M:%S",
        "%H:%M:%S%.f",
        "%H:%M",
        "%I:%M:%S %p",
        "%I:%M %p",
        "%H%M%S",
    ];
    for fmt in TIME_FMTS {
        if let Ok(t) = NaiveTime::parse_from_str(trimmed, fmt) {
            return Some(t);
        }
    }
    // Excel fractional day (0.0 <= f < 1.0)
    if let Ok(frac) = trimmed.parse::<f64>() {
        if frac.is_finite() && (0.0..1.0).contains(&frac) {
            let secs = (frac * 86_400.0).round() as u32;
            let clamped = secs.min(86_399);
            return NaiveTime::from_num_seconds_from_midnight_opt(clamped, 0);
        }
    }
    None
}

/// Combine separate Date and Time columns into `DateTime<Utc>` (default IST +05:30).
pub fn parse_indian_date_and_time(date_raw: &str, time_raw: &str) -> Option<DateTime<Utc>> {
    let d_trim = date_raw.trim();
    let t_trim = time_raw.trim();

    if t_trim.is_empty() {
        return parse_indian_timestamp(d_trim);
    }

    // Handle Excel serial date + Excel fractional time
    if let (Ok(d_ser), Ok(t_frac)) = (d_trim.parse::<f64>(), t_trim.parse::<f64>()) {
        if (20_000.0..=80_000.0).contains(&d_ser) && (0.0..1.0).contains(&t_frac) {
            return excel_serial_to_utc(d_ser.floor() + t_frac);
        }
    }

    // Handle Excel serial date + string time
    if let Ok(d_ser) = d_trim.parse::<f64>() {
        if (20_000.0..=80_000.0).contains(&d_ser) {
            if let (Some(base_utc), Some(t)) =
                (excel_serial_to_utc(d_ser.floor()), parse_time_only(t_trim))
            {
                let ist_date = base_utc.with_timezone(&ist_offset()).date_naive();
                let ndt = ist_date.and_time(t);
                return ist_offset()
                    .from_local_datetime(&ndt)
                    .single()
                    .map(|dt| dt.with_timezone(&Utc));
            }
        }
    }

    // Direct parsed date + parsed time
    if let (Some(date), Some(time)) = (parse_indian_date_only(d_trim), parse_time_only(t_trim)) {
        let ndt = date.and_time(time);
        return ist_offset()
            .from_local_datetime(&ndt)
            .single()
            .map(|dt| dt.with_timezone(&Utc));
    }

    // Fallback: concatenate and parse via full timestamp parser
    let combined = format!("{d_trim} {t_trim}");
    parse_indian_timestamp(&combined)
}

/// Parse an INR currency value (supports Indian comma grouping `1,25,000.00`,
/// `Rs. 50000`, `INR 10000`, `₹50,000`, `-`, blank).
/// Returns `Ok(None)` for blank/`-`, `Ok(Some(value))` for valid numeric values,
/// and `Err(reason)` for unparseable garbage.
pub fn parse_inr_amount(raw: &str) -> Result<Option<f64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "-" | "--" | "nil" | "n/a" | "na" | "null" | "0.00-" | ""
    ) {
        return Ok(None);
    }

    let mut s = trimmed.to_string();
    // Strip currency symbols / prefixes / suffixes
    for token in [
        "Rs.", "RS.", "rs.", "Rs", "RS", "rs", "INR", "inr", "₹", "/-",
    ] {
        s = s.replace(token, "");
    }
    s = s.trim().to_string();

    // Detect optional negative sign via parentheses e.g. "(1,500.00)"
    let mut is_negative = false;
    if s.starts_with('(') && s.ends_with(')') && s.len() > 2 {
        is_negative = true;
        s = s[1..s.len() - 1].trim().to_string();
    }

    // Strip optional trailing Cr/Dr tags sometimes attached to balance cells
    let upper_end = s.to_ascii_uppercase();
    if upper_end.ends_with(" CR") || upper_end.ends_with(" DR") {
        let len = s.len();
        s = s[..len - 3].trim().to_string();
    } else if (upper_end.ends_with("CR") || upper_end.ends_with("DR")) && s.len() > 2 {
        let prefix = s[..s.len() - 2].trim();
        if prefix.chars().any(|c| c.is_ascii_digit()) {
            s = prefix.to_string();
        }
    }

    // Remove Indian/Western commas and spaces
    s = s.replace([',', ' '], "");
    if s.is_empty() || s == "-" {
        return Ok(None);
    }

    let parsed = s
        .parse::<f64>()
        .map_err(|_| format!("Invalid INR currency amount '{trimmed}'"))?;
    if !parsed.is_finite() {
        return Err(format!("Non-finite INR currency amount '{trimmed}'"));
    }
    let signed = if is_negative && parsed > 0.0 {
        -parsed
    } else {
        parsed
    };
    let rounded = (signed * 100.0).round() / 100.0;
    Ok(Some(rounded))
}

/// Parse non-negative call duration in seconds (`145`, `145.0`, `00:02:25`, `02:25`).
pub fn parse_duration_seconds(raw: &str) -> Result<i32, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Missing duration".to_string());
    }
    if trimmed.contains(':') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        match parts.len() {
            3 => {
                let h: i32 = parts[0]
                    .trim()
                    .parse()
                    .map_err(|_| format!("Invalid duration '{trimmed}'"))?;
                let m: i32 = parts[1]
                    .trim()
                    .parse()
                    .map_err(|_| format!("Invalid duration '{trimmed}'"))?;
                let s: i32 = parts[2]
                    .trim()
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .parse()
                    .map_err(|_| format!("Invalid duration '{trimmed}'"))?;
                if h < 0 || m < 0 || s < 0 {
                    return Err(format!("Negative duration '{trimmed}'"));
                }
                return Ok(h * 3600 + m * 60 + s);
            }
            2 => {
                let m: i32 = parts[0]
                    .trim()
                    .parse()
                    .map_err(|_| format!("Invalid duration '{trimmed}'"))?;
                let s: i32 = parts[1]
                    .trim()
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .parse()
                    .map_err(|_| format!("Invalid duration '{trimmed}'"))?;
                if m < 0 || s < 0 {
                    return Err(format!("Negative duration '{trimmed}'"));
                }
                return Ok(m * 60 + s);
            }
            _ => return Err(format!("Invalid duration '{trimmed}'")),
        }
    }

    let cleaned = trimmed
        .trim_end_matches("sec")
        .trim_end_matches("SEC")
        .trim_end_matches("s")
        .trim_end_matches("S")
        .trim();

    if let Ok(i) = cleaned.parse::<i32>() {
        if i < 0 {
            return Err(format!("Negative duration '{trimmed}'"));
        }
        return Ok(i);
    }
    if let Ok(f) = cleaned.parse::<f64>() {
        if !f.is_finite() || f < 0.0 {
            return Err(format!("Negative or non-finite duration '{trimmed}'"));
        }
        return Ok(f.round() as i32);
    }

    Err(format!("Non-numeric duration '{trimmed}'"))
}

/// Parse IPDR data volume in bytes, supporting suffixes (`KB`, `MB`, `GB`) and header unit hints.
pub fn parse_data_volume_bytes(
    raw: &str,
    header_hint: Option<&str>,
) -> Result<Option<i64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "-" | "n/a" | "na" | "null"
        )
    {
        return Ok(None);
    }

    let upper = trimmed.to_ascii_uppercase().replace(',', "");
    let (num_part, multiplier): (&str, f64) = if let Some(n) = upper.strip_suffix("GB") {
        (n.trim(), 1024.0 * 1024.0 * 1024.0)
    } else if let Some(n) = upper.strip_suffix("MB") {
        (n.trim(), 1024.0 * 1024.0)
    } else if let Some(n) = upper.strip_suffix("KB") {
        (n.trim(), 1024.0)
    } else if let Some(n) = upper.strip_suffix("BYTES") {
        (n.trim(), 1.0)
    } else if let Some(n) = upper.strip_suffix('B') {
        (n.trim(), 1.0)
    } else {
        let hint_mult = match header_hint.map(|h| h.to_ascii_lowercase()) {
            Some(ref h) if h.contains("(gb)") || h.contains(" gb") => 1024.0 * 1024.0 * 1024.0,
            Some(ref h) if h.contains("(mb)") || h.contains(" mb") => 1024.0 * 1024.0,
            Some(ref h) if h.contains("(kb)") || h.contains(" kb") => 1024.0,
            _ => 1.0,
        };
        (upper.as_str(), hint_mult)
    };

    let val: f64 = num_part
        .parse()
        .map_err(|_| format!("Invalid data volume '{trimmed}'"))?;
    if !val.is_finite() || val < 0.0 {
        return Err(format!("Negative or invalid data volume '{trimmed}'"));
    }
    Ok(Some((val * multiplier).round() as i64))
}

/// Normalize CDR call type into locked DB enum (`IN`, `OUT`, `SMS_IN`, `SMS_OUT`, `CF`, `OTHER`).
pub fn normalize_call_type(raw: &str) -> &'static str {
    let u = raw.trim().to_ascii_uppercase();
    if u.is_empty() {
        return "OTHER";
    }
    if u == "CF"
        || u.contains("FORWARD")
        || u.starts_with("CFU")
        || u.starts_with("CFB")
        || u.starts_with("CFN")
        || u == "CALL-FWD"
        || u == "FWD"
    {
        return "CF";
    }
    if u == "SMS_IN"
        || u == "SMS IN"
        || u == "SMS-IN"
        || u == "SMS-MT"
        || u == "SMS MT"
        || u == "INCOMING SMS"
        || u == "MT-SMS"
    {
        return "SMS_IN";
    }
    if u == "SMS_OUT"
        || u == "SMS OUT"
        || u == "SMS-OUT"
        || u == "SMS-MO"
        || u == "SMS MO"
        || u == "OUTGOING SMS"
        || u == "MO-SMS"
    {
        return "SMS_OUT";
    }
    if u == "IN"
        || u == "INCOMING"
        || u == "MT"
        || u == "MTC"
        || u == "VOICE IN"
        || u == "VOICE-IN"
        || u == "CALL IN"
        || u == "INCOMING CALL"
        || u == "TERMINATING"
    {
        return "IN";
    }
    if u == "OUT"
        || u == "OUTGOING"
        || u == "MO"
        || u == "MOC"
        || u == "VOICE OUT"
        || u == "VOICE-OUT"
        || u == "CALL OUT"
        || u == "OUTGOING CALL"
        || u == "ORIGINATING"
    {
        return "OUT";
    }
    "OTHER"
}

/// Validate and canonicalize an IPv4 or IPv6 address string.
pub fn normalize_ip(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return None;
    }
    IpAddr::from_str(trimmed).ok().map(|ip| ip.to_string())
}

/// Classify DoT IPDR NAT type strictly into locked DB enum:
/// `'IPV4_NO_NAT' | 'IPV4_CGNAT' | 'IPV6_NO_NAT' | 'IPV6_NAT'`.
pub fn classify_nat_type(source_ip: &str, public_ip: Option<&str>) -> Option<&'static str> {
    let src = IpAddr::from_str(source_ip).ok()?;
    let has_distinct_public = public_ip
        .and_then(|p| IpAddr::from_str(p).ok())
        .map(|pub_ip| pub_ip != src)
        .unwrap_or(false);

    match src {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat_range = octets[0] == 100 && (64..=127).contains(&octets[1]);
            let is_private_v4 = octets[0] == 10
                || (octets[0] == 172 && (16..=31).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 168);
            if has_distinct_public || is_cgnat_range || is_private_v4 {
                Some("IPV4_CGNAT")
            } else {
                Some("IPV4_NO_NAT")
            }
        }
        IpAddr::V6(_) => {
            if has_distinct_public {
                Some("IPV6_NAT")
            } else {
                Some("IPV6_NO_NAT")
            }
        }
    }
}

/// Normalize bank transaction mode strictly into locked DB enum:
/// `'UPI' | 'IMPS' | 'NEFT' | 'RTGS' | 'ATM' | 'POS' | 'CHEQUE' | 'CASH' | 'OTHER'`.
pub fn normalize_bank_mode(mode_raw: Option<&str>, narration: &str) -> &'static str {
    let combined = format!(
        "{} {}",
        mode_raw.unwrap_or_default().to_ascii_uppercase(),
        narration.to_ascii_uppercase()
    );
    if combined.contains("UPI")
        || combined.contains("@OK")
        || combined.contains("@YBL")
        || combined.contains("@IBL")
        || combined.contains("@PAYTM")
    {
        "UPI"
    } else if combined.contains("IMPS") {
        "IMPS"
    } else if combined.contains("NEFT") {
        "NEFT"
    } else if combined.contains("RTGS") {
        "RTGS"
    } else if combined.contains("ATM") || combined.contains("ATW") || combined.contains("NWD") {
        "ATM"
    } else if combined.contains("POS") || combined.contains("ECOM") || combined.contains("CARD") {
        "POS"
    } else if combined.contains("CHEQUE") || combined.contains("CHQ") || combined.contains("CLG") {
        "CHEQUE"
    } else if combined.contains("CASH") || combined.contains("CSH") {
        "CASH"
    } else {
        "OTHER"
    }
}

static UPI_VPA_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b([a-z0-9._-]{2,64}@[a-z]{2,20})\b").unwrap());
static UTR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b([A-Z]{4}[A-Z0-9]{10,18})\b").unwrap());
static RRN_12_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(\d{12})\b").unwrap());
static PHONE_IN_TEXT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b([6-9]\d{9})\b").unwrap());

/// Extract counterparty (UPI VPA or structured beneficiary name) from a bank narration.
pub fn extract_bank_counterparty(narration: &str) -> Option<String> {
    if let Some(cap) = UPI_VPA_RE.captures(narration) {
        return Some(cap[1].to_ascii_lowercase());
    }

    // Structured slash-delimited narrations:
    // e.g. "UPI/DR/432198765432/KARTHIK SUBRAMANIAN/SBIN/..."
    // e.g. "IMPS/P2A/432112345678/ARUN KUMAR/HDFC"
    // e.g. "NEFT/SBINH25319001234/PRIYA TRADERS/ICIC"
    let slash_parts: Vec<&str> = narration
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if slash_parts.len() >= 3 {
        for part in &slash_parts[1..] {
            let upper = part.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                "DR" | "CR"
                    | "P2A"
                    | "P2P"
                    | "UPI"
                    | "IMPS"
                    | "NEFT"
                    | "RTGS"
                    | "IN"
                    | "OUT"
                    | "TRANSFER"
                    | "TRF"
                    | "SBIN"
                    | "HDFC"
                    | "ICIC"
                    | "IDIB"
                    | "UTIB"
                    | "CNRB"
                    | "YESB"
                    | "KKBK"
            ) {
                continue;
            }
            // Skip pure numeric references
            if part.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            // Skip UTR-like alphanumeric tokens (4 letters + 10+ digits/alnum with no spaces)
            if !part.contains(' ')
                && part.len() >= 14
                && part.bytes().filter(|b| b.is_ascii_digit()).count() >= 8
            {
                continue;
            }
            if part.len() >= 3 {
                return Some(part.to_string());
            }
        }
    }

    // Dash-delimited narration e.g. "TO TRANSFER-NEFT-SBINH25319001234-RAVI ENTERPRISES"
    let dash_parts: Vec<&str> = narration
        .split('-')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if dash_parts.len() >= 3 {
        if let Some(last) = dash_parts.last() {
            if last.len() >= 3 && last.chars().any(|c| c.is_ascii_alphabetic()) {
                return Some((*last).to_string());
            }
        }
    }

    None
}

/// Extract UTR / UPI 12-digit RRN / IMPS reference number from narration when not provided in a column.
pub fn extract_bank_reference(explicit_ref: Option<&str>, narration: &str) -> Option<String> {
    if let Some(r) = explicit_ref {
        let cleaned = r.trim();
        if !cleaned.is_empty()
            && !matches!(
                cleaned.to_ascii_lowercase().as_str(),
                "-" | "--" | "n/a" | "na" | "null"
            )
        {
            return Some(cleaned.to_string());
        }
    }

    // Look for standard Indian bank UTR (e.g. SBINH25319001234, HDFCR520251115123456)
    for cap in UTR_RE.captures_iter(narration) {
        let candidate = &cap[1];
        let digits = candidate.bytes().filter(|b| b.is_ascii_digit()).count();
        if digits >= 6 {
            return Some(candidate.to_ascii_uppercase());
        }
    }

    // Look for 12-digit UPI RRN / IMPS reference
    if let Some(cap) = RRN_12_RE.captures(narration) {
        return Some(cap[1].to_string());
    }

    None
}

/// Extract any 10-digit Indian mobile numbers embedded in text (e.g. UPI VPA `9840000101@ybl`).
pub fn extract_embedded_indian_phones(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for cap in PHONE_IN_TEXT_RE.captures_iter(text) {
        let phone = cap[1].to_string();
        if !out.contains(&phone) {
            out.push(phone);
        }
    }
    out
}

/// Normalize bank account number (trim, remove spaces/hyphens, keep alphanumeric).
pub fn normalize_account_number(raw: &str) -> Option<String> {
    let trimmed = strip_trailing_dot_zero(raw.trim());
    let cleaned: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cleaned.len() >= 6 {
        Some(cleaned.to_ascii_uppercase())
    } else {
        None
    }
}

/// Sniff known Indian telecom operator from header/metadata text.
pub fn sniff_telecom_operator(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("reliance jio")
        || lower.contains("rjil")
        || lower.contains("jio infocomm")
        || lower.contains("jio")
    {
        Some("Jio".to_string())
    } else if lower.contains("bharti airtel") || lower.contains("airtel") {
        Some("Airtel".to_string())
    } else if lower.contains("vodafone idea")
        || lower.contains("vil ")
        || lower.contains(" vi ")
        || lower.contains("vodafone")
        || lower.contains("idea cellular")
    {
        Some("Vi".to_string())
    } else if lower.contains("bharat sanchar") || lower.contains("bsnl") {
        Some("BSNL".to_string())
    } else {
        None
    }
}

/// Sniff known Indian bank name from statement metadata lines.
pub fn sniff_bank_name(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("state bank of india") || lower.contains("sbi") {
        Some("State Bank of India".to_string())
    } else if lower.contains("hdfc bank") || lower.contains("hdfc") {
        Some("HDFC Bank".to_string())
    } else if lower.contains("icici bank") || lower.contains("icici") {
        Some("ICICI Bank".to_string())
    } else if lower.contains("indian bank") {
        Some("Indian Bank".to_string())
    } else if lower.contains("axis bank") {
        Some("Axis Bank".to_string())
    } else if lower.contains("canara bank") {
        Some("Canara Bank".to_string())
    } else if lower.contains("indian overseas bank") || lower.contains("iob") {
        Some("Indian Overseas Bank".to_string())
    } else if lower.contains("punjab national bank") || lower.contains("pnb") {
        Some("Punjab National Bank".to_string())
    } else {
        None
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

/// Safely truncate a raw excerpt string for `parse_rejections` storage.
pub fn truncate_excerpt(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        raw.to_string()
    } else {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(3)).collect();
        s.push_str("...");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    #[test]
    fn normalizes_indian_mobile_variants_and_preserves_others() {
        let a = normalize_indian_phone("+91 98400-00101").unwrap();
        assert_eq!(a.normalized, "9840000101");
        assert_eq!(a.kind, PhoneKind::IndianMobile);
        assert_eq!(a.raw, "+91 98400-00101");

        assert_eq!(
            normalize_phone_str("919840000101").as_deref(),
            Some("9840000101")
        );
        assert_eq!(
            normalize_phone_str("09840000101").as_deref(),
            Some("9840000101")
        );
        assert_eq!(
            normalize_phone_str("9840000101").as_deref(),
            Some("9840000101")
        );

        let land = normalize_indian_phone("044-28154321").unwrap();
        assert_eq!(land.normalized, "04428154321");
        assert_eq!(land.kind, PhoneKind::Landline);

        let sc = normalize_indian_phone("1930").unwrap();
        assert_eq!(sc.normalized, "1930");
        assert_eq!(sc.kind, PhoneKind::Shortcode);

        let intl = normalize_indian_phone("+1-415-555-0199").unwrap();
        assert_eq!(intl.normalized, "+14155550199");
        assert_eq!(intl.kind, PhoneKind::International);

        let sms = normalize_indian_phone("VM-HDFCBK").unwrap();
        assert_eq!(sms.normalized, "VM-HDFCBK");
        assert_eq!(sms.kind, PhoneKind::Shortcode);
    }

    #[test]
    fn imei_luhn_and_imsi_operator_derivation() {
        let check = compute_imei_check_digit("86123456789012").unwrap();
        let valid_imei = format!("86123456789012{check}");
        let norm = normalize_imei(&valid_imei).unwrap();
        assert_eq!(norm.tac, "86123456");
        assert_eq!(norm.luhn_valid, Some(true));
        assert!(norm.warning.is_none());

        let bad_digit = if check == '0' { '1' } else { '0' };
        let invalid_imei = format!("86123456789012{bad_digit}");
        let bad = normalize_imei(&invalid_imei).unwrap();
        assert_eq!(bad.luhn_valid, Some(false));
        assert!(bad.warning.is_some());

        let jio_imsi = normalize_imsi("405869001234567").unwrap();
        assert_eq!(jio_imsi.derived_operator, Some("Jio"));

        let airtel_imsi = normalize_imsi("404400012345678").unwrap();
        assert_eq!(airtel_imsi.derived_operator, Some("Airtel"));

        let unknown_imsi = normalize_imsi("310410123456789").unwrap();
        assert_eq!(unknown_imsi.derived_operator, None);
    }

    #[test]
    fn parses_indian_timestamps_and_inr_amounts() {
        let dt1 = parse_indian_timestamp("15-11-2025 14:30:00").unwrap();
        assert_eq!(dt1.hour(), 9); // 14:30 IST == 09:00 UTC
        assert_eq!(dt1.minute(), 0);

        let dt2 = parse_indian_date_and_time("15/11/2025", "02:15:30").unwrap();
        let ist = dt2.with_timezone(&ist_offset());
        assert_eq!(ist.hour(), 2);
        assert_eq!(ist.minute(), 15);
        assert_eq!(ist.second(), 30);

        let dt3 = parse_indian_timestamp("45976.6041666667").unwrap();
        let ist3 = dt3.with_timezone(&ist_offset());
        assert_eq!(ist3.hour(), 14);
        assert_eq!(ist3.minute(), 30);

        assert_eq!(parse_inr_amount("1,25,000.00").unwrap(), Some(125000.0));
        assert_eq!(parse_inr_amount("Rs. 50,000").unwrap(), Some(50000.0));
        assert_eq!(parse_inr_amount("INR 10000.50").unwrap(), Some(10000.5));
        assert_eq!(parse_inr_amount("-").unwrap(), None);
        assert_eq!(parse_inr_amount("   ").unwrap(), None);
        assert!(parse_inr_amount("NOT_A_NUMBER").is_err());
    }

    #[test]
    fn normalizes_iccid_and_cgi() {
        assert_eq!(
            normalize_iccid("8991-8690-1234-5678-901F").as_deref(),
            Some("8991869012345678901")
        );
        assert_eq!(
            normalize_cell_id("404/40/12345/67890").as_deref(),
            Some("404-40-12345-67890")
        );
        assert_eq!(
            normalize_cell_id("40440-12345-67890").as_deref(),
            Some("404-40-12345-67890")
        );
    }
}
