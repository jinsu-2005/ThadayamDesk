//! Evidence parsers and batched ingestion pipeline (FR-5.1 .. FR-5.6).
//! Owned by Agent 2 (`parsers-intel` — branch `feat/parsers-correlation`).

pub mod bank;
pub mod caf;
pub mod cdr;
pub mod ipdr;
pub mod normalizers;
pub mod pipeline;
pub mod tabular;

pub use bank::{parse_bank_file, BankParseOutput, ParsedBankRow};
pub use caf::{parse_caf_file, CafParseOutput, ParsedCafRow};
pub use cdr::{parse_cdr_file, CdrParseOutput, ParsedCdrRow};
pub use ipdr::{parse_ipdr_file, IpdrParseOutput, ParsedIpdrRow};
pub use pipeline::{
    bulk_insert_bank_transactions, bulk_insert_caf_records, bulk_insert_cdr_records,
    bulk_insert_ipdr_records, bulk_insert_rejections, parse_selected_files,
};
