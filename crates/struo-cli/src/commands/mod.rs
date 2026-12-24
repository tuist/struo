//! Subcommand implementations. Each verb lives in its own module; the
//! dispatcher in [`crate::main`] routes parsed [`crate::cli::Cmd`] into
//! these.

pub mod artifacts;
pub mod auth;
pub mod bazel;
pub mod cache;
pub mod cargo;
pub mod change_tracker;
pub mod compatibility;
pub mod connect;
pub mod edit;
pub mod evidence;
pub mod exec;
pub mod fingerprint;
pub mod graph;
pub(crate) mod loops;
pub(crate) mod manifest_file;
pub mod mcp;
pub(crate) mod orchestrated;
pub mod query;
pub mod run;
pub mod runtime;
pub mod sound_seed;
pub(crate) mod suggest;
pub mod surface;
pub mod swift;
pub(crate) mod test_coverage;
pub mod test_schedule;
pub mod toolchain;
pub(crate) mod toolchain_facts;
pub mod triggers;
pub mod util;
pub mod verification;
pub(crate) mod workflows;
pub mod xcodebuild;
