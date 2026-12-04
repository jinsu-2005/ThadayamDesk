//! Multi-Bank Statement Parser (FR-5.4).
//!
//! Supports SBI, HDFC, ICICI, Indian Bank, and generic statement layouts across
//! CSV, XLSX, XLS, and native text-layer PDF (`lopdf`). Handles both separate
//! Debit/Credit columns and single Amount + Dr/Cr indicator columns, extracts
//! transaction mode, counterparty (UPI VPA / beneficiary), and UTR/RRN
//! reference numbers while preserving exact `source_row_or_page` provenance.

use crate::contracts::RejectedRowInfo;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::parsers::normalizers::{
    extract_bank_counterparty, extract_bank_reference, normalize_account_number,
    normalize_bank_mode, parse_indian_date_and_time, parse_indian_timestamp, parse_inr_amount,
    sniff_bank_name, truncate_excerpt,
};
use crate::parsers::tabular::{
    canonical_header, extract_pdf_pages_text, is_blank_row, read_tabular_rows, row_excerpt,
};
use chrono::{DateTime, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ParsedBankRow {
    pub source_row_or_page: String,
    pub account_number: Option<String>,
    pub bank_name: Option<String>,
    pub txn_date: DateTime<Utc>,
    pub narration: String,
    pub debit_amount: Option<f64>,
    pub credit_amount: Option<f64>,
    pub balance_amount: Option<f64>,
    pub mode: Option<String>,
    pub counterparty: Option<String>,
    pub reference_number: Option<String>,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct BankParseOutput {
    pub records: Vec<ParsedBankRow>,
    pub rows_read: i32,
    pub rows_duplicate: i32,
    pub rejected_rows: Vec<RejectedRowInfo>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct BankColumns {
    txn_date: Option<usize>,
    txn_time: Option<usize>,
    narration: Option<usize>,
    debit: Option<usize>,
    credit: Option<usize>,
    amount: Option<usize>,
    dr_cr: Option<usize>,
    balance: Option<usize>,
    mode: Option<usize>,
    counterparty: Option<usize>,
    reference: Option<usize>,
    account_number: Option<usize>,
    bank_name: Option<usize>,
}

impl BankColumns {
    fn has_required(&self) -> bool {
        self.txn_date.is_some()
            && self.narration.is_some()
            && ((self.debit.is_some() || self.credit.is_some()) || self.amount.is_some())
    }

    fn missing_required_names(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.txn_date.is_none() {
            missing.push("txn_date");
        }
        if self.narration.is_none() {
            missing.push("narration");
        }
        if self.debit.is_none() && self.credit.is_none() && self.amount.is_none() {
            missing.push("debit/credit or amount");
        }
        missing
    }

    fn matched_count(&self) -> usize {
        [
            self.txn_date,
            self.narration,
            self.debit,
            self.credit,
            self.amount,
            self.dr_cr,
            self.balance,
            self.mode,
            self.reference,
        ]
        .into_iter()
        .flatten()
        .count()
    }
}

#[derive(Hash, PartialEq, Eq)]
struct BankDedupKey {
    account: Option<String>,
    ts_secs: i64,
    narration: String,
    debit_paise: Option<i64>,
    credit_paise: Option<i64>,
    reference: Option<String>,
}

static ACCOUNT_META_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:account\s*(?:no\.?|number|#)|a/c\s*(?:no\.?|number)?|acct\.?\s*(?:no\.?|number)?)\s*[:\-]?\s*([A-Z0-9]{6,24})").unwrap()
});

static PDF_TXN_LINE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(\d{2}[-/]\d{2}[-/]\d{4}|\d{4}[-/]\d{2}[-/]\d{2}|\d{2}-[A-Za-z]{3}-\d{4})(?:\s+(\d{2}:\d{2}(?::\d{2})?))?\s+(.+)$").unwrap()
});

static PDF_DRCR_LINE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(.*?)\s+(DR|CR|DEBIT|CREDIT)\s+((?:Rs\.?|INR|₹)?\s*[\d,]+(?:\.\d{1,2})?)(?:\s+((?:Rs\.?|INR|₹)?\s*-?[\d,]+(?:\.\d{1,2})?))?\s*$").unwrap()
});

fn map_bank_header(cells: &[String]) -> BankColumns {
    let mut cols = BankColumns::default();
    for (idx, raw) in cells.iter().enumerate() {
        let h = canonical_header(raw);
        if h.is_empty() {
            continue;
        }
        if cols.txn_date.is_none()
            && matches!(
                h.as_str(),
                "txn date"
                    | "transaction date"
                    | "tran date"
                    | "date"
                    | "posting date"
                    | "txn date time"
                    | "txn datetime"
                    | "transaction datetime"
                    | "date time"
                    | "date and time"
                    | "value date"
            )
        {
            // Prefer explicit txn_date over value_date if encountered earlier; allow override below
            cols.txn_date = Some(idx);
            continue;
        }
        if matches!(
            h.as_str(),
            "txn date" | "transaction date" | "tran date" | "txn datetime"
        ) {
            cols.txn_date = Some(idx);
            continue;
        }
        if cols.txn_time.is_none() && matches!(h.as_str(), "txn time" | "time" | "transaction time")
        {
            cols.txn_time = Some(idx);
            continue;
        }
        if cols.narration.is_none()
            && matches!(
                h.as_str(),
                "narration"
                    | "description"
                    | "particulars"
                    | "remarks"
                    | "transaction remarks"
                    | "details"
                    | "transaction details"
                    | "tran particulars"
            )
        {
            cols.narration = Some(idx);
            continue;
        }
        if cols.debit.is_none()
            && matches!(
                h.as_str(),
                "debit"
                    | "debit amount"
                    | "debit inr"
                    | "debit rs"
                    | "withdrawal"
                    | "withdrawal amt"
                    | "withdrawal amt inr"
                    | "withdrawal amount"
                    | "dr amount"
                    | "dr amt"
            )
        {
            cols.debit = Some(idx);
            continue;
        }
        if cols.credit.is_none()
            && matches!(
                h.as_str(),
                "credit"
                    | "credit amount"
                    | "credit inr"
                    | "credit rs"
                    | "deposit"
                    | "deposit amt"
                    | "deposit amt inr"
                    | "deposit amount"
                    | "cr amount"
                    | "cr amt"
            )
        {
            cols.credit = Some(idx);
            continue;
        }
        if cols.amount.is_none()
            && matches!(
                h.as_str(),
                "amount" | "txn amount" | "transaction amount" | "amount inr" | "amt" | "amount rs"
            )
        {
            cols.amount = Some(idx);
            continue;
        }
        if cols.dr_cr.is_none()
            && matches!(
                h.as_str(),
                "dr cr"
                    | "cr dr"
                    | "type"
                    | "txn type"
                    | "indicator"
                    | "dc"
                    | "d c"
                    | "debit credit"
            )
        {
            cols.dr_cr = Some(idx);
            continue;
        }
        if cols.balance.is_none()
            && matches!(
                h.as_str(),
                "balance"
                    | "closing balance"
                    | "running balance"
                    | "bal"
                    | "balance inr"
                    | "balance rs"
                    | "available balance"
            )
        {
            cols.balance = Some(idx);
            continue;
        }
        if cols.mode.is_none()
            && matches!(
                h.as_str(),
                "mode" | "channel" | "payment mode" | "instrument" | "txn mode"
            )
        {
            cols.mode = Some(idx);
            continue;
        }
        if cols.counterparty.is_none()
            && matches!(
                h.as_str(),
                "counterparty" | "beneficiary" | "payee" | "party" | "vpa"
            )
        {
            cols.counterparty = Some(idx);
            continue;
        }
        if cols.reference.is_none()
            && matches!(
                h.as_str(),
                "ref no"
                    | "ref no cheque no"
                    | "reference"
                    | "reference no"
                    | "reference number"
                    | "utr"
                    | "utr no"
                    | "chq ref no"
                    | "cheque no"
                    | "tran id"
                    | "transaction id"
                    | "rrn"
            )
        {
            cols.reference = Some(idx);
            continue;
        }
        if cols.account_number.is_none()
            && matches!(
                h.as_str(),
                "account number" | "account no" | "a c no" | "acct no" | "acc no"
            )
        {
            cols.account_number = Some(idx);
            continue;
        }
        if cols.bank_name.is_none() && matches!(h.as_str(), "bank" | "bank name") {
            cols.bank_name = Some(idx);
        }
    }
    cols
}

fn sniff_account_number(text: &str) -> Option<String> {
    ACCOUNT_META_RE.captures(text).and_then(|c| {
        let candidate = &c[1];
        if candidate.bytes().filter(|b| b.is_ascii_digit()).count() >= 6 {
            normalize_account_number(candidate)
        } else {
            None
        }
    })
}

/// Parse a bank statement file (CSV, XLSX, XLS, or native text-layer PDF) strictly read-only.
pub fn parse_bank_file(path: &Path) -> AppResult<BankParseOutput> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "csv" | "txt" | "tsv" | "xlsx" | "xls" | "xlsb" | "ods" => parse_bank_tabular(path),
        "pdf" => parse_bank_pdf(path),
        other => Err(AppError::new(
            ErrorCode::UnsupportedFile,
            format!(
                "Unsupported bank statement format '.{other}' for {}",
                path.display()
            ),
        )),
    }
}

fn parse_bank_tabular(path: &Path) -> AppResult<BankParseOutput> {
    let rows = read_tabular_rows(path)?;
    let mut warnings = Vec::new();
    let mut rejected_rows = Vec::new();
    let mut records = Vec::new();
    let mut seen: HashSet<BankDedupKey> = HashSet::new();

    let mut file_bank_name: Option<String> = None;
    let mut file_account_no: Option<String> = None;

    let mut header_pos: Option<usize> = None;
    let mut cols = BankColumns::default();
    let mut best_partial: Option<(usize, usize, Vec<&'static str>)> = None;
    let mut scanned = 0usize;

    for (idx, row) in rows.iter().enumerate() {
        if is_blank_row(&row.cells) {
            continue;
        }
        scanned += 1;
        let candidate = map_bank_header(&row.cells);
        if candidate.has_required() {
            header_pos = Some(idx);
            cols = candidate;
            break;
        }
        let line_text = row.cells.join(" ");
        if file_bank_name.is_none() {
            file_bank_name = sniff_bank_name(&line_text);
        }
        if file_account_no.is_none() {
            file_account_no = sniff_account_number(&line_text);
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
        let reason = if let Some((partial_idx, _score, missing)) =
            best_partial.filter(|(_, s, _)| *s >= 1)
        {
            let msg = format!(
                "Bank statement header at row {} is missing required column(s): {}",
                rows[partial_idx].row_number,
                missing.join(", ")
            );
            warnings.push(msg.clone());
            for r in rows.iter().skip(partial_idx + 1) {
                if is_blank_row(&r.cells) {
                    continue;
                }
                rows_read += 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: r.row_number,
                    raw_excerpt: row_excerpt(&r.cells),
                    reason: msg.clone(),
                });
            }
            if rows_read == 0 {
                rows_read = 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: rows[partial_idx].row_number,
                    raw_excerpt: row_excerpt(&rows[partial_idx].cells),
                    reason: msg.clone(),
                });
            }
            msg
        } else {
            let msg = "Unexpected bank statement headers: could not detect date, narration, and amount/debit/credit columns".to_string();
            warnings.push(msg.clone());
            if let Some(first) = rows.iter().find(|r| !is_blank_row(&r.cells)) {
                rows_read = 1;
                rejected_rows.push(RejectedRowInfo {
                    row_number: first.row_number,
                    raw_excerpt: row_excerpt(&first.cells),
                    reason: msg.clone(),
                });
            }
            msg
        };
        let _ = reason;
        return Ok(BankParseOutput {
            records,
            rows_read,
            rows_duplicate: 0,
            rejected_rows,
            warnings,
        });
    };

    let skipped_meta = rows[..hdr_idx]
        .iter()
        .filter(|r| !is_blank_row(&r.cells))
        .count();
    if skipped_meta > 0 {
        warnings.push(format!(
            "Skipped {skipped_meta} metadata row(s) before bank statement header at row {}",
            rows[hdr_idx].row_number
        ));
    }

    let mut rows_read = 0i32;
    let mut rows_duplicate = 0i32;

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

        let date_raw = cell_at(cols.txn_date);
        let time_raw = cell_at(cols.txn_time);
        let txn_date = if time_raw.is_empty() {
            parse_indian_timestamp(date_raw)
        } else {
            parse_indian_date_and_time(date_raw, time_raw)
        };
        let Some(txn_date) = txn_date else {
            rejected_rows.push(RejectedRowInfo {
                row_number: row.row_number,
                raw_excerpt: row_excerpt(&row.cells),
                reason: format!(
                    "Malformed or missing transaction date '{}'",
                    truncate_excerpt(date_raw, 48)
                ),
            });
            continue;
        };

        let narration = cell_at(cols.narration).to_string();
        if narration.is_empty() {
            rejected_rows.push(RejectedRowInfo {
                row_number: row.row_number,
                raw_excerpt: row_excerpt(&row.cells),
                reason: "Missing transaction narration/description".to_string(),
            });
            continue;
        }

        let (debit_amount, credit_amount) = match extract_debit_credit(&cols, &cell_at) {
            Ok(pair) => pair,
            Err(reason) => {
                rejected_rows.push(RejectedRowInfo {
                    row_number: row.row_number,
                    raw_excerpt: row_excerpt(&row.cells),
                    reason,
                });
                continue;
            }
        };

        if debit_amount.is_none() && credit_amount.is_none() {
            let lower_narr = narration.to_ascii_lowercase();
            if lower_narr.contains("opening balance") || lower_narr.contains("closing balance") {
                warnings.push(format!(
                    "Row {}: skipped balance-only summary row '{}'",
                    row.row_number,
                    truncate_excerpt(&narration, 60)
                ));
                continue;
            }
            rejected_rows.push(RejectedRowInfo {
                row_number: row.row_number,
                raw_excerpt: row_excerpt(&row.cells),
                reason: "Missing both debit and credit amounts".to_string(),
            });
            continue;
        }

        let balance_amount = match cols.balance {
            Some(idx) => match parse_inr_amount(cell_at(Some(idx))) {
                Ok(v) => v,
                Err(reason) => {
                    rejected_rows.push(RejectedRowInfo {
                        row_number: row.row_number,
                        raw_excerpt: row_excerpt(&row.cells),
                        reason,
                    });
                    continue;
                }
            },
            None => None,
        };

        let account_number = normalize_account_number(cell_at(cols.account_number))
            .or_else(|| file_account_no.clone());
        let bank_name = {
            let b = cell_at(cols.bank_name);
            if !b.is_empty() {
                Some(b.to_string())
            } else {
                file_bank_name.clone()
            }
        };
        let explicit_mode = {
            let m = cell_at(cols.mode);
            if m.is_empty() {
                None
            } else {
                Some(m)
            }
        };
        let mode = Some(normalize_bank_mode(explicit_mode, &narration).to_string());

        let counterparty = {
            let c = cell_at(cols.counterparty);
            if !c.is_empty() && !matches!(c.to_ascii_lowercase().as_str(), "-" | "n/a" | "na") {
                Some(c.to_string())
            } else {
                extract_bank_counterparty(&narration)
            }
        };

        let explicit_ref = {
            let r = cell_at(cols.reference);
            if r.is_empty() {
                None
            } else {
                Some(r)
            }
        };
        let reference_number = extract_bank_reference(explicit_ref, &narration);

        let key = BankDedupKey {
            account: account_number.clone(),
            ts_secs: txn_date.timestamp(),
            narration: narration.clone(),
            debit_paise: debit_amount.map(|v| (v * 100.0).round() as i64),
            credit_paise: credit_amount.map(|v| (v * 100.0).round() as i64),
            reference: reference_number.clone(),
        };
        let is_duplicate = !seen.insert(key);
        if is_duplicate {
            rows_duplicate += 1;
        }

        records.push(ParsedBankRow {
            source_row_or_page: format!("Row {}", row.row_number),
            account_number,
            bank_name,
            txn_date,
            narration,
            debit_amount,
            credit_amount,
            balance_amount,
            mode,
            counterparty,
            reference_number,
            is_duplicate,
        });
    }

    if rows_duplicate > 0 {
        warnings.push(format!(
            "Detected {rows_duplicate} duplicate bank transaction row(s) within file (flagged with is_duplicate=true)"
        ));
    }

    Ok(BankParseOutput {
        records,
        rows_read,
        rows_duplicate,
        rejected_rows,
        warnings,
    })
}

fn extract_debit_credit<'a>(
    cols: &BankColumns,
    cell_at: &impl Fn(Option<usize>) -> &'a str,
) -> Result<(Option<f64>, Option<f64>), String> {
    if cols.debit.is_some() || cols.credit.is_some() {
        let d = parse_inr_amount(cell_at(cols.debit))?;
        let c = parse_inr_amount(cell_at(cols.credit))?;
        if let Some(dv) = d {
            if dv < 0.0 {
                return Err(format!("Negative debit amount {dv}"));
            }
        }
        if let Some(cv) = c {
            if cv < 0.0 {
                return Err(format!("Negative credit amount {cv}"));
            }
        }
        // Treat explicit 0.00 in one column when the other column is positive as None
        let clean_d = d.filter(|&v| v > 0.0);
        let clean_c = c.filter(|&v| v > 0.0);
        return Ok((clean_d, clean_c));
    }

    let amt_opt = parse_inr_amount(cell_at(cols.amount))?;
    let Some(amt) = amt_opt else {
        return Ok((None, None));
    };

    if let Some(dc_idx) = cols.dr_cr {
        let dc = cell_at(Some(dc_idx)).trim().to_ascii_uppercase();
        if amt < 0.0 {
            return Err(format!(
                "Negative transaction amount {amt} with Dr/Cr indicator"
            ));
        }
        match dc.as_str() {
            "DR" | "D" | "DEBIT" | "W" | "WDL" | "WITHDRAWAL" => Ok((Some(amt), None)),
            "CR" | "C" | "CREDIT" | "DEP" | "DEPOSIT" => Ok((None, Some(amt))),
            _ => Err(format!("Invalid Dr/Cr indicator '{dc}'")),
        }
    } else if amt < 0.0 {
        Ok((Some(amt.abs()), None))
    } else if amt > 0.0 {
        Ok((None, Some(amt)))
    } else {
        Ok((None, None))
    }
}

fn parse_bank_pdf(path: &Path) -> AppResult<BankParseOutput> {
    let pages = extract_pdf_pages_text(path)?;
    let mut records = Vec::new();
    let mut rejected_rows = Vec::new();
    let mut warnings = Vec::new();
    let mut seen: HashSet<BankDedupKey> = HashSet::new();

    let mut file_bank_name: Option<String> = None;
    let mut file_account_no: Option<String> = None;
    let mut rows_read = 0i32;
    let mut rows_duplicate = 0i32;

    for (page_num, text) in pages {
        if text.trim().is_empty() {
            warnings.push(format!(
                "Page {page_num} contains no selectable text layer (may require OCR)"
            ));
            continue;
        }
        if file_bank_name.is_none() {
            file_bank_name = sniff_bank_name(&text);
        }
        if file_account_no.is_none() {
            file_account_no = sniff_account_number(&text);
        }

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(caps) = PDF_TXN_LINE_RE.captures(trimmed) else {
                continue;
            };
            rows_read += 1;
            let date_str = &caps[1];
            let time_str = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let rest = caps[3].trim();

            let txn_date = if time_str.is_empty() {
                parse_indian_timestamp(date_str)
            } else {
                parse_indian_date_and_time(date_str, time_str)
            };
            let Some(txn_date) = txn_date else {
                rejected_rows.push(RejectedRowInfo {
                    row_number: page_num,
                    raw_excerpt: truncate_excerpt(trimmed, 280),
                    reason: format!("Page {page_num}: invalid transaction date '{date_str}'"),
                });
                continue;
            };

            // Pattern 1: pipe-delimited PDF table line (`date | narration | DR/CR | amount | balance` or `date | narration | debit | credit | balance`)
            // Pattern 2: space-delimited `<narration> DR|CR <amount> [balance]`
            let parsed_line = if rest.contains('|') {
                parse_pdf_pipe_txn(rest)
            } else if let Some(drcr_caps) = PDF_DRCR_LINE_RE.captures(rest) {
                let narration = drcr_caps[1].trim().to_string();
                let dc = drcr_caps[2].to_ascii_uppercase();
                let amt_res = parse_inr_amount(&drcr_caps[3]);
                let bal_res = drcr_caps
                    .get(4)
                    .map(|m| parse_inr_amount(m.as_str()))
                    .transpose()
                    .map(|o| o.flatten());
                match (amt_res, bal_res) {
                    (Ok(Some(amt)), Ok(bal)) => {
                        let (d, c) = if dc.starts_with('D') {
                            (Some(amt), None)
                        } else {
                            (None, Some(amt))
                        };
                        Ok((narration, d, c, bal))
                    }
                    (Err(e), _) | (_, Err(e)) => Err(e),
                    _ => Err("Missing amount in PDF transaction line".to_string()),
                }
            } else {
                Err(format!(
                    "Page {page_num}: could not parse amount/DrCr columns from PDF transaction line"
                ))
            };

            match parsed_line {
                Ok((narration, debit_amount, credit_amount, balance_amount)) => {
                    let mode = Some(normalize_bank_mode(None, &narration).to_string());
                    let counterparty = extract_bank_counterparty(&narration);
                    let reference_number = extract_bank_reference(None, &narration);
                    let key = BankDedupKey {
                        account: file_account_no.clone(),
                        ts_secs: txn_date.timestamp(),
                        narration: narration.clone(),
                        debit_paise: debit_amount.map(|v| (v * 100.0).round() as i64),
                        credit_paise: credit_amount.map(|v| (v * 100.0).round() as i64),
                        reference: reference_number.clone(),
                    };
                    let is_duplicate = !seen.insert(key);
                    if is_duplicate {
                        rows_duplicate += 1;
                    }
                    records.push(ParsedBankRow {
                        source_row_or_page: format!("Page {page_num}"),
                        account_number: file_account_no.clone(),
                        bank_name: file_bank_name.clone(),
                        txn_date,
                        narration,
                        debit_amount,
                        credit_amount,
                        balance_amount,
                        mode,
                        counterparty,
                        reference_number,
                        is_duplicate,
                    });
                }
                Err(reason) => {
                    rejected_rows.push(RejectedRowInfo {
                        row_number: page_num,
                        raw_excerpt: truncate_excerpt(trimmed, 280),
                        reason,
                    });
                }
            }
        }
    }

    Ok(BankParseOutput {
        records,
        rows_read,
        rows_duplicate,
        rejected_rows,
        warnings,
    })
}

fn parse_pdf_pipe_txn(
    rest: &str,
) -> Result<(String, Option<f64>, Option<f64>, Option<f64>), String> {
    let cleaned = rest.trim().trim_start_matches('|').trim_end_matches('|');
    let parts: Vec<&str> = cleaned.split('|').map(str::trim).collect();
    if parts.len() < 3 {
        return Err("Insufficient pipe-delimited columns in PDF transaction line".to_string());
    }
    let narration = parts[0].to_string();
    let p1_upper = parts[1].to_ascii_uppercase();
    if matches!(p1_upper.as_str(), "DR" | "CR" | "DEBIT" | "CREDIT") {
        let amt = parse_inr_amount(parts[2])?
            .ok_or_else(|| "Missing amount in PDF Dr/Cr transaction".to_string())?;
        let bal = parts
            .get(3)
            .map(|s| parse_inr_amount(s))
            .transpose()?
            .flatten();
        if p1_upper.starts_with('D') {
            Ok((narration, Some(amt), None, bal))
        } else {
            Ok((narration, None, Some(amt), bal))
        }
    } else {
        let debit = parse_inr_amount(parts[1])?.filter(|&v| v > 0.0);
        let credit = parse_inr_amount(parts[2])?.filter(|&v| v > 0.0);
        let bal = parts
            .get(3)
            .map(|s| parse_inr_amount(s))
            .transpose()?
            .flatten();
        if debit.is_none() && credit.is_none() {
            return Err("Missing both debit and credit amounts in PDF line".to_string());
        }
        Ok((narration, debit, credit, bal))
    }
}
