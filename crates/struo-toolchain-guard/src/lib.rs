//! The toolchain guard.
//!
//! An action that names paths inside a toolchain installation is wrapped by
//! this helper on the executing host. The guard locates each root, checks
//! its evidence against the digest the facts record holds, expands the
//! toolchain placeholders, runs the command, checks the evidence again, and
//! for relocatable actions makes sure no host spelling of a root reaches the
//! outputs. It runs no toolchain code and no shell.
//!
//! The guard is versioned by [`PROTOCOL`]. The manifest format, the evidence
//! digest format, the marker format and [`RESERVED_STATUS`] change only
//! with it.

mod evidence;
mod locate;
mod manifest;
mod marker;
mod normalize;
mod run;
mod stat;

pub use evidence::{root_digest, EVIDENCE_FORMAT};
pub use locate::{locate, measure, survey, Candidate, MeasuredRoot, MAX_READ_BYTES};
pub use manifest::{
    DigestRequest, Entry, EntryKind, Manifest, Measurement, Root, Verified, Within,
};
pub use marker::{Marker, MarkerCode, RootObservation};
pub use run::{run, RunError};
pub use stat::{measure_stable, stat_fingerprint, stat_fingerprint_settled_before, SETTLE_WINDOW};

/// The guard protocol version this binary implements.
pub const PROTOCOL: u32 = 1;

/// The exit status the guard uses when it wrote a marker. The marker, not
/// the status, decides the outcome: a command may exit with this status too.
pub const RESERVED_STATUS: i32 = 213;

/// The text that starts every toolchain root placeholder.
pub const PLACEHOLDER_PREFIX: &str = "{{struo.toolchain:";

/// The placeholder for root `root` of toolchain instance `instance`.
#[must_use]
pub fn placeholder(instance: &str, root: &str) -> String {
    format!("{PLACEHOLDER_PREFIX}{instance}:{root}}}}}")
}

/// A locate candidate that matches exactly `path`, so an executor can put a
/// location it found on its host ahead of the record's globs.
#[must_use]
pub fn literal_candidate(path: &std::path::Path) -> Option<String> {
    path.to_str().map(glob::Pattern::escape)
}
