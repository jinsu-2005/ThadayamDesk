//! Module owned by Agent 4 (LLM Adapter & Documents — feat/llm-adapter-docs).
//! Pure-Rust DOCX, PDF, and plain-text email draft writers plus versioned
//! forensic document generation (`FR-4.3`, `FR-4.4`, `FR-12.1..12.6`).

pub mod docx_writer;
pub mod email_writer;
pub mod generator;
pub mod pdf_writer;

pub use docx_writer::{write_docx_bytes, DocumentRenderPayload};
pub use email_writer::write_email_draft_bytes;
pub use generator::{DocumentActor, DocumentGenerator};
pub use pdf_writer::write_pdf_bytes;
