//! Shared read-only tabular (CSV, XLSX, XLS) and text-layer PDF (`lopdf`) extractors
//! with exact 1-based physical line/row/page provenance tracking.

use crate::error::{AppError, AppResult, ErrorCode};
use calamine::{open_workbook_auto, Data, Reader};
use lopdf::Document;
use std::fs::OpenOptions;
use std::io::BufReader;
use std::path::Path;

/// A single extracted tabular row preserving its exact 1-based physical row/line number.
#[derive(Debug, Clone)]
pub struct NumberedRow {
    pub row_number: i32,
    pub cells: Vec<String>,
}

/// Normalize a header cell string for alias matching (lowercase, single spaces, strip punctuation noise).
pub fn canonical_header(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.trim().trim_start_matches('\u{feff}').chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Returns true if every cell in the row is empty or whitespace.
pub fn is_blank_row(cells: &[String]) -> bool {
    cells.iter().all(|c| c.trim().is_empty())
}

/// Join cells into a compact raw excerpt for rejection logs.
pub fn row_excerpt(cells: &[String]) -> String {
    let joined = cells.join(" | ");
    crate::parsers::normalizers::truncate_excerpt(&joined, 280)
}

/// Read a CSV, XLSX, or XLS file strictly read-only into `Vec<NumberedRow>`
/// with exact 1-based line/row provenance.
pub fn read_tabular_rows(path: &Path) -> AppResult<Vec<NumberedRow>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "csv" | "txt" | "tsv" => read_csv_rows(path),
        "xlsx" | "xls" | "xlsb" | "ods" => read_excel_rows(path),
        other => Err(AppError::new(
            ErrorCode::UnsupportedFile,
            format!(
                "Unsupported tabular extension '.{other}' for {}",
                path.display()
            ),
        )),
    }
}

/// Stream a CSV file row-by-row via callback to keep memory footprint low on 100k+ row files.
pub fn stream_csv_rows<F>(path: &Path, mut on_row: F) -> AppResult<()>
where
    F: FnMut(i32, &csv::StringRecord) -> AppResult<()>,
{
    let file = OpenOptions::new()
        .read(true)
        .write(false)
        .open(path)
        .map_err(|e| {
            AppError::new(
                ErrorCode::ParseError,
                format!("Failed to open CSV file '{}': {e}", path.display()),
            )
        })?;
    let reader = BufReader::with_capacity(128 * 1024, file);
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::None)
        .from_reader(reader);

    let mut record = csv::StringRecord::new();
    let mut fallback_line: i32 = 0;

    loop {
        let pos_before = rdr.position().line() as i32;
        match rdr.read_record(&mut record) {
            Ok(true) => {
                fallback_line += 1;
                let line_num = record
                    .position()
                    .map(|p| p.line() as i32)
                    .unwrap_or_else(|| {
                        if pos_before > 0 {
                            pos_before
                        } else {
                            fallback_line
                        }
                    })
                    .max(1);
                on_row(line_num, &record)?;
            }
            Ok(false) => break,
            Err(err) => {
                return Err(AppError::new(
                    ErrorCode::ParseError,
                    format!("CSV read error in '{}': {err}", path.display()),
                ));
            }
        }
    }
    Ok(())
}

fn read_csv_rows(path: &Path) -> AppResult<Vec<NumberedRow>> {
    let mut rows = Vec::new();
    stream_csv_rows(path, |line_num, rec| {
        let cells: Vec<String> = rec
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if i == 0 && line_num == 1 {
                    s.trim_start_matches('\u{feff}').to_string()
                } else {
                    s.to_string()
                }
            })
            .collect();
        rows.push(NumberedRow {
            row_number: line_num,
            cells,
        });
        Ok(())
    })?;
    Ok(rows)
}

fn read_excel_rows(path: &Path) -> AppResult<Vec<NumberedRow>> {
    let mut workbook = open_workbook_auto(path).map_err(|e| {
        AppError::new(
            ErrorCode::ParseError,
            format!("Failed to open spreadsheet '{}': {e}", path.display()),
        )
    })?;

    let sheet_names = workbook.sheet_names().to_vec();
    if sheet_names.is_empty() {
        return Err(AppError::new(
            ErrorCode::ParseError,
            format!("Spreadsheet '{}' contains no worksheets", path.display()),
        ));
    }

    // Pick first non-empty worksheet
    for sheet in &sheet_names {
        if let Ok(range) = workbook.worksheet_range(sheet) {
            if range.is_empty() {
                continue;
            }
            let start_row = range.start().map(|(r, _)| r as i32).unwrap_or(0);
            let mut rows = Vec::with_capacity(range.height());
            for (idx, row) in range.rows().enumerate() {
                let row_number = start_row + (idx as i32) + 1;
                let cells = row.iter().map(calamine_cell_to_string).collect();
                rows.push(NumberedRow { row_number, cells });
            }
            return Ok(rows);
        }
    }

    Ok(Vec::new())
}

fn calamine_cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            // Preserve large integer identifiers (phone numbers, 15-digit IMEIs, 15-digit IMSIs,
            // 19-digit ICCIDs up to f64 exact integer range) without trailing `.0` or scientific notation.
            if f.is_finite() && f.fract().abs() < 1e-6 && f.abs() < 9_007_199_254_740_992.0 {
                (f.round() as i64).to_string()
            } else {
                format!("{f}")
            }
        }
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => {
            // Excel serial float stored directly; preserve numeric value for normalizer
            format!("{}", dt.as_f64())
        }
        Data::DateTimeIso(s) => s.clone(),
        Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("{e:?}"),
    }
}

/// Extract text per 1-based page from a native text-layer PDF using `lopdf`.
pub fn extract_pdf_pages_text(path: &Path) -> AppResult<Vec<(i32, String)>> {
    let doc = Document::load(path).map_err(|e| {
        AppError::new(
            ErrorCode::ParseError,
            format!("Failed to read PDF '{}': {e}", path.display()),
        )
    })?;

    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(AppError::new(
            ErrorCode::ParseError,
            format!("PDF '{}' has no pages", path.display()),
        ));
    }

    let mut page_nums: Vec<u32> = pages.keys().copied().collect();
    page_nums.sort_unstable();

    let mut out = Vec::with_capacity(page_nums.len());
    for page_num in page_nums {
        let native = doc.extract_text(&[page_num]).ok().unwrap_or_default();
        let fallback = extract_page_text_fallback(&doc, pages[&page_num]);
        let native_lines = native.lines().filter(|l| !l.trim().is_empty()).count();
        let fallback_lines = fallback.lines().filter(|l| !l.trim().is_empty()).count();
        let extracted = if !native.trim().is_empty() && native_lines >= fallback_lines {
            native
        } else if !fallback.trim().is_empty() {
            fallback
        } else {
            native
        };
        out.push((page_num as i32, extracted));
    }
    Ok(out)
}

/// Fallback text extractor for simple PDF content streams (`Tj` / `TJ` operators)
/// when font encoding maps aren't present in synthetic/lightweight PDFs.
fn extract_page_text_fallback(doc: &Document, page_id: lopdf::ObjectId) -> String {
    let Ok(content_bytes) = doc.get_page_content(page_id) else {
        return String::new();
    };
    let Ok(content) = lopdf::content::Content::decode(&content_bytes) else {
        return String::new();
    };

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for op in content.operations {
        match op.operator.as_str() {
            "Tj" => {
                if let Some(lopdf::Object::String(bytes, _)) = op.operands.first() {
                    current.push_str(&String::from_utf8_lossy(bytes));
                }
            }
            "TJ" => {
                if let Some(lopdf::Object::Array(items)) = op.operands.first() {
                    for item in items {
                        if let lopdf::Object::String(bytes, _) = item {
                            current.push_str(&String::from_utf8_lossy(bytes));
                        }
                    }
                }
            }
            "T*" | "Td" | "TD" | "Tm" | "ET" => {
                if !current.trim().is_empty() {
                    lines.push(current.trim().to_string());
                    current.clear();
                }
            }
            _ => {}
        }
    }
    if !current.trim().is_empty() {
        lines.push(current.trim().to_string());
    }
    lines.join("\n")
}
