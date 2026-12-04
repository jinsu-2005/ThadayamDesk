//! Pure plain-text (`.txt`) RFC-style email draft writer (FR-12.5, FR-4.3).
//! Explicitly NEVER connects to any SMTP server or sends email.
//! Includes Case Number, generating user, and timestamp — and NEVER includes
//! source file names, source SHA-256 hashes, or the report disclaimer (FR-4.3).

use crate::documents::docx_writer::DocumentRenderPayload;

/// Renders a plain-text RFC-style email draft as UTF-8 bytes.
pub fn write_email_draft_bytes(payload: &DocumentRenderPayload) -> Vec<u8> {
    let body_trimmed = payload.body_text.trim();
    let has_to_header = body_trimmed
        .lines()
        .take(5)
        .any(|l| l.to_ascii_lowercase().starts_with("to:"));
    let has_subject_header = body_trimmed
        .lines()
        .take(5)
        .any(|l| l.to_ascii_lowercase().starts_with("subject:"));

    let mut out = String::new();
    if !has_to_header {
        out.push_str("To: [Recipient Nodal Officer Email]\n");
    }
    if !has_subject_header {
        out.push_str(&format!(
            "Subject: {} (Case {})\n",
            payload.title, payload.crime_number
        ));
    }
    out.push_str(&format!(
        "Date: {} ({})\n",
        payload.generated_at_utc, payload.generated_at_ist
    ));
    out.push_str(&format!("Case-Number: {}\n", payload.crime_number));
    out.push_str(&format!(
        "Generated-By: {} ({})\n",
        payload.generated_by_full_name, payload.generated_by_username
    ));
    out.push_str(&format!("Draft-Version: v{}\n", payload.version));
    out.push_str("\n");
    out.push_str(body_trimmed);
    out.push_str("\n\n---\n");
    out.push_str(&format!(
        "Prepared by {} ({}) | Case {} | {}\n",
        payload.generated_by_full_name,
        payload.generated_by_username,
        payload.crime_number,
        payload.generated_at_utc
    ));

    out.into_bytes()
}
