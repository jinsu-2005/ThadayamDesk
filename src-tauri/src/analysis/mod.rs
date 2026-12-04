//! Deterministic investigative analysis, pattern detection, cross-case
//! correlation, and provenance-backed record query modules (FR-2.4, FR-8.1 .. FR-8.6).
//! Owned by Agent 2 (`parsers-intel` — branch `feat/parsers-correlation`).

pub mod correlation;
pub mod patterns;
pub mod profile;
pub mod records_query;

pub use correlation::{find_cross_case_links, find_cross_case_links_for_values};
pub use patterns::{
    detect_case_patterns, detect_case_patterns_with_config, PatternDetectionConfig,
    PATTERN_INDICATOR_DISCLAIMER,
};
pub use profile::{
    build_suspect_activity_breakdown, build_suspect_profile, get_top_contacts, DailyCallActivity,
    SuspectActivityBreakdown,
};
pub use records_query::{
    inspect_source_record, query_bank, query_caf, query_cdr, query_ipdr, BankQueryFilter,
    CafQueryFilter, CdrQueryFilter, IpdrQueryFilter, PagedResult,
};
