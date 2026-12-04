//! Case management, strict officer isolation, read-only evidence scanning,
//! format/record-type detection, and forensic SHA-256 verification.

pub mod case_service;
pub mod scanner;

pub use case_service::{validate_crime_number, CaseService};
pub use scanner::{detect_record_type, EvidenceScanner};
