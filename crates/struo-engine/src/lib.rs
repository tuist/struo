//! Runs the target graph: resolves deferred definitions, analyzes targets, and
//! executes the actions they declare.
//!
//! The commands in `struo-cli` choose what to run and how to report it. Public
//! async methods return boxed futures, so the engine is compiled here once
//! instead of again in every crate that awaits it.

pub mod action;
pub mod analysis;
pub mod build_receipt;
pub mod catalog;
pub mod configuration;
mod definitions;
pub mod verb;

use std::path::Path;

use anyhow::Result;

pub use configuration::ResolvedConfiguration;
pub use definitions::{resolve_definitions, validate_test_child_admission, DefinitionScope};

pub struct InventoryProjection {
    pub srcs: bool,
    pub attrs: Vec<String>,
}

/// Parse `--config` override strings and merge them over the
/// workspace-declared configuration into the invocation-scoped
/// configuration that build, lint, run, and test consume.
pub fn resolve_invocation_configuration(
    workspace: &Path,
    overrides: &[String],
) -> Result<ResolvedConfiguration> {
    let parsed = configuration::parse_overrides(overrides)?;
    configuration::resolve(workspace, &parsed)
}
