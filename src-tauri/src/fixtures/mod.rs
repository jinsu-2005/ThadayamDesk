//! Synthetic Tamil Nadu Cyber Crime Wing evidence fixtures and 100k CDR generator.
//! Owned by Agent 2 (`parsers-intel` — branch `feat/parsers-correlation`).

pub mod pdf_gen;
pub mod synthetic;

pub use synthetic::{
    generate_100k_cdr_csv, BenchmarkDatasetMeta, SyntheticCaseAFiles, SyntheticCaseBFiles,
    SyntheticCaseFixture, SYNTHETIC_ASSOCIATE_PHONE, SYNTHETIC_FORWARD_TARGET_PHONE,
    SYNTHETIC_SHARED_PUBLIC_IP, SYNTHETIC_SUSPECT_ACCOUNT, SYNTHETIC_SUSPECT_IMEI,
    SYNTHETIC_SUSPECT_IMSI, SYNTHETIC_SUSPECT_PHONE,
};
