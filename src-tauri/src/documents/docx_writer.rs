//! Pure-Rust standards-compliant OOXML `.docx` generator using `zip`.
//! Preserves full UTF-8 Tamil + English text with clean forensic typography and metadata tables.
//! Strictly enforces FR-4.3 conditional inclusion of source file SHA-256 manifest & report disclaimer.

use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::contracts::{SourceFileHashEntry, MANDATORY_REPORT_DISCLAIMER};
use crate::error::{AppError, AppResult, ErrorCode};

/// Structured document rendering payload shared across DOCX, PDF, and TXT writers.
#[derive(Debug, Clone)]
pub struct DocumentRenderPayload {
    pub title: String,
    pub doc_type: String, // "REPORT" | "LETTER" | "EMAIL_DRAFT"
    pub crime_number: String,
    pub police_station: String,
    pub district: String,
    pub version: i32,
    pub generated_by_username: String,
    pub generated_by_full_name: String,
    pub generated_at_utc: String,
    pub generated_at_ist: String,
    pub body_text: String,
    pub source_file_hashes: Vec<SourceFileHashEntry>,
    pub disclaimer_included: bool,
}

/// Escapes text safely for XML 1.0 text nodes while preserving full UTF-8 Tamil + English characters.
fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Strip illegal XML 1.0 control characters except \t, \n, \r
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn paragraph_xml(
    text: &str,
    style: Option<&str>,
    bold: bool,
    color_hex: Option<&str>,
    sz_half_pt: Option<u32>,
) -> String {
    let mut ppr = String::new();
    if let Some(st) = style {
        ppr.push_str(&format!(r#"<w:pStyle w:val="{st}"/>"#));
    }
    ppr.push_str(r#"<w:spacing w:after="120" w:line="260" w:lineRule="auto"/>"#);

    let mut rpr = String::from(
        r#"<w:rFonts w:ascii="Noto Sans" w:hAnsi="Noto Sans" w:cs="Nirmala UI" w:eastAsia="Nirmala UI"/>"#,
    );
    if bold {
        rpr.push_str("<w:b/>");
    }
    if let Some(color) = color_hex {
        rpr.push_str(&format!(r#"<w:color w:val="{color}"/>"#));
    }
    if let Some(sz) = sz_half_pt {
        rpr.push_str(&format!(r#"<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>"#));
    }

    let escaped = escape_xml(text);
    format!(
        r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{escaped}</w:t></w:r></w:p>"#
    )
}

fn table_row_xml(cells: &[(&str, bool, Option<&str>)]) -> String {
    let mut row = String::from("<w:tr>");
    for (text, bold, fill) in cells {
        let shd = fill
            .map(|f| format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{f}"/>"#))
            .unwrap_or_default();
        let p = paragraph_xml(text, None, *bold, Some("111827"), Some(18));
        row.push_str(&format!(
            r#"<w:tc><w:tcPr>{shd}<w:tcMar><w:top w:w="80" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tcMar></w:tcPr>{p}</w:tc>"#
        ));
    }
    row.push_str("</w:tr>");
    row
}

fn table_xml(rows: &[String]) -> String {
    let borders = concat!(
        r#"<w:tblBorders>"#,
        r#"<w:top w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>"#,
        r#"<w:bottom w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>"#,
        r#"<w:left w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>"#,
        r#"<w:right w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>"#,
        r#"<w:insideV w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>"#,
        r#"</w:tblBorders>"#
    );
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/>{borders}</w:tblPr>{}</w:tbl>"#,
        rows.join("")
    )
}

fn build_document_xml(payload: &DocumentRenderPayload) -> String {
    let mut body = String::new();

    // Official header banner
    body.push_str(&paragraph_xml(
        "TAMIL NADU POLICE — CYBER CRIME WING (THADAYAMDESK)",
        Some("Heading2"),
        true,
        Some("1E3A8A"),
        Some(22),
    ));
    body.push_str(&paragraph_xml(
        &payload.title,
        Some("Heading1"),
        true,
        Some("0F172A"),
        Some(30),
    ));

    // Forensic Metadata Table (always includes Case Number, User, Timestamp per FR-4.3)
    let user_label = format!(
        "{} ({})",
        payload.generated_by_full_name, payload.generated_by_username
    );
    let ts_label = format!(
        "{} | {}",
        payload.generated_at_utc, payload.generated_at_ist
    );
    let station_label = format!("{}, {}", payload.police_station, payload.district);
    let version_label = format!("{} — v{}", payload.doc_type, payload.version);

    let meta_rows = vec![
        table_row_xml(&[
            ("Case Number (Crime No.)", true, Some("F1F5F9")),
            (&payload.crime_number, true, None),
        ]),
        table_row_xml(&[
            ("Police Station / District", true, Some("F1F5F9")),
            (&station_label, false, None),
        ]),
        table_row_xml(&[
            ("Document Type / Version", true, Some("F1F5F9")),
            (&version_label, false, None),
        ]),
        table_row_xml(&[
            ("Generated By", true, Some("F1F5F9")),
            (&user_label, false, None),
        ]),
        table_row_xml(&[
            ("Generated Timestamp", true, Some("F1F5F9")),
            (&ts_label, false, None),
        ]),
    ];
    body.push_str(&table_xml(&meta_rows));
    body.push_str(&paragraph_xml("", None, false, None, Some(16)));

    // Body paragraphs
    for line in payload.body_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            body.push_str(&paragraph_xml("", None, false, None, Some(16)));
            continue;
        }
        let is_heading = trimmed.starts_with("1.")
            || trimmed.starts_with("2.")
            || trimmed.starts_with("3.")
            || trimmed.starts_with("4.")
            || trimmed.starts_with("REQUISITION ")
            || trimmed.starts_with("CASE INVESTIGATION SUMMARY");
        if is_heading {
            body.push_str(&paragraph_xml(
                trimmed,
                Some("Heading2"),
                true,
                Some("1E3A8A"),
                Some(22),
            ));
        } else {
            body.push_str(&paragraph_xml(
                trimmed,
                None,
                false,
                Some("111827"),
                Some(20),
            ));
        }
    }

    // FR-4.3 STRICT: ONLY REPORT includes Source Evidence Files + SHA-256 hashes + Report Disclaimer!
    // LETTER MUST NEVER include source file hashes or the report disclaimer!
    if payload.disclaimer_included && payload.doc_type == "REPORT" {
        body.push_str(&paragraph_xml("", None, false, None, Some(16)));
        body.push_str(&paragraph_xml(
            "Source Evidence Files & SHA-256 Integrity Manifest",
            Some("Heading2"),
            true,
            Some("1E3A8A"),
            Some(22),
        ));

        let mut hash_rows = vec![table_row_xml(&[
            ("Source File Name", true, Some("E2E8F0")),
            ("Original Raw-Byte SHA-256 Hash", true, Some("E2E8F0")),
        ])];
        if payload.source_file_hashes.is_empty() {
            hash_rows.push(table_row_xml(&[
                ("No evidence files attached", false, None),
                ("N/A", false, None),
            ]));
        } else {
            for entry in &payload.source_file_hashes {
                hash_rows.push(table_row_xml(&[
                    (&entry.file_name, false, None),
                    (&entry.sha256_hash, false, None),
                ]));
            }
        }
        body.push_str(&table_xml(&hash_rows));
        body.push_str(&paragraph_xml("", None, false, None, Some(16)));

        // Verbatim mandatory FR-4.3 report disclaimer
        body.push_str(&paragraph_xml(
            MANDATORY_REPORT_DISCLAIMER,
            None,
            true,
            Some("991B1B"),
            Some(20),
        ));
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    {body}
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1080" w:right="1080" w:bottom="1080" w:left="1080"/>
    </w:sectPr>
  </w:body>
</w:document>"#
    )
}

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

const DOCUMENT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const STYLES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:rPr>
      <w:rFonts w:ascii="Noto Sans" w:hAnsi="Noto Sans" w:cs="Nirmala UI"/>
      <w:sz w:val="20"/>
      <w:szCs w:val="20"/>
    </w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="Normal"/>
    <w:rPr><w:b/><w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:basedOn w:val="Normal"/>
    <w:rPr><w:b/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr>
  </w:style>
</w:styles>"#;

/// Generates a standards-compliant OOXML `.docx` file as bytes.
pub fn write_docx_bytes(payload: &DocumentRenderPayload) -> AppResult<Vec<u8>> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);

    let document_xml = build_document_xml(payload);
    let entries: [(&str, &str); 5] = [
        ("[Content_Types].xml", CONTENT_TYPES_XML),
        ("_rels/.rels", ROOT_RELS_XML),
        ("word/_rels/document.xml.rels", DOCUMENT_RELS_XML),
        ("word/styles.xml", STYLES_XML),
        ("word/document.xml", &document_xml),
    ];

    for (path, xml) in entries {
        zip.start_file(path, options).map_err(|e| {
            AppError::new(
                ErrorCode::DocumentGenerationFailed,
                format!("Failed creating DOCX entry '{path}': {e}"),
            )
        })?;
        zip.write_all(xml.as_bytes()).map_err(|e| {
            AppError::new(
                ErrorCode::DocumentGenerationFailed,
                format!("Failed writing DOCX entry '{path}': {e}"),
            )
        })?;
    }

    let finished = zip.finish().map_err(|e| {
        AppError::new(
            ErrorCode::DocumentGenerationFailed,
            format!("Failed finalizing DOCX archive: {e}"),
        )
    })?;

    Ok(finished.into_inner())
}
