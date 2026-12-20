//! Durable evidence records for action outcomes.
//!
//! Evidence is provenance, not cache. The action cache answers whether
//! an output can be reused; evidence records what happened so humans
//! and agents can query recent engineering state without scraping
//! command output. Findings records add what a review concluded and which
//! code it covered, so Struo can tell whether the conclusion still applies.

mod coverage;
mod entity;
mod findings;
mod findings_entity;
mod findings_store;
pub(crate) mod migration;
mod record;
mod store;

pub use coverage::{
    exclusions_are_normalized, normalize_exclusions, About, ChangedPaths, Exclusion, Freshness,
    FreshnessCheck, GitObject, Repository, CHANGED_PATHS_LIMIT,
};
pub use findings::{
    sort_findings, ConcludedBy, ConcluderKind, Finding, FindingLocation, FindingsRecord,
    FindingsStatus, RecordedBy, Severity, FINDINGS_SCHEMA, FINDINGS_TYPE,
    MAX_FINDINGS_RECORD_BYTES,
};
pub use findings_store::{FindingsFilter, FindingsGroup, ImportOutcome};
pub use record::{EvidenceCacheState, EvidenceRecord, EvidenceStatus, EvidenceSubject};
pub use store::EvidenceStore;
