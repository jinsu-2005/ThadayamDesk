//! Minimal pure-Rust text-layer PDF generator using `lopdf` for synthetic CAF
//! and Bank Statement test fixtures.

use crate::error::{AppError, AppResult, ErrorCode};
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use std::path::Path;

/// Write a valid multi-page PDF 1.4 file with selectable text layers (`Helvetica`).
pub fn write_text_pdf(path: &Path, pages_lines: &[Vec<String>]) -> AppResult<()> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();

    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });

    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut page_ids = Vec::with_capacity(pages_lines.len());

    for lines in pages_lines {
        let mut ops = Vec::new();
        ops.push(Operation::new("BT", vec![]));
        ops.push(Operation::new(
            "Tf",
            vec![Object::Name(b"F1".to_vec()), Object::Integer(10)],
        ));
        ops.push(Operation::new("TL", vec![Object::Integer(14)]));
        ops.push(Operation::new(
            "Td",
            vec![Object::Integer(40), Object::Integer(780)],
        ));

        for (idx, line) in lines.iter().enumerate() {
            if idx > 0 {
                ops.push(Operation::new(
                    "Td",
                    vec![Object::Integer(0), Object::Integer(-14)],
                ));
            }
            ops.push(Operation::new(
                "Tj",
                vec![Object::string_literal(line.as_str())],
            ));
        }
        ops.push(Operation::new("ET", vec![]));

        let content = Content { operations: ops };
        let encoded = content.encode().map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to encode PDF content stream: {e}"),
            )
        })?;
        let content_id = doc.add_object(Stream::new(dictionary! {}, encoded));

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        page_ids.push(page_id);
    }

    let kids: Vec<Object> = page_ids.iter().map(|&id| Object::Reference(id)).collect();
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => page_ids.len() as i64,
        }),
    );

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    doc.save(path).map_err(|e| {
        AppError::new(
            ErrorCode::InternalError,
            format!("Failed to save synthetic PDF '{}': {e}", path.display()),
        )
    })?;
    Ok(())
}
