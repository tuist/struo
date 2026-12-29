//! Starlark target kind implementation analysis.
//!
//! Target kind schemas declared in the prelude carry an optional `impl`
//! callable. The analysis pass evaluates that callable for one target
//! at a time with a `ctx` dict and collects the actions the impl
//! declares through generic globals.
//!
//! The exported Rust surface is deliberately generic. Toolchain
//! discovery, SDK names, triples, binary formats, and source filters
//! live in Starlark module files, while Rust provides execution and data
//! plumbing.

mod action_history;
mod declared_args;
mod declared_inputs;
mod engine;
mod globals;
mod local_state;
mod metadata;
mod presentation;
mod property_list;
mod provider;
mod repository;
mod resources;

pub use resources::{
    analysis_resource_pool, with_analysis_resources, with_analysis_resources_blocking,
};

pub use globals::{
    flush_host_tree_digest_caches, inherited_environment_sha256, is_command,
    receipt_observation_holds, recorded_commands_hold, tracked_read_observations,
};
mod store;
mod transitive_set;
mod values;

use std::collections::BTreeMap;

use crate::target::AttrValue;

pub use declared_args::DeclaredArgs;
pub use declared_inputs::{DeclaredInputs, InputFragment};
pub use engine::{
    analyze_target, canonical_requested_targets, target_kind_has_impl, AnalysisEngine,
    AnalysisFailure, AnalysisOptions, AnalysisResult, ExpandedGraph,
};
pub use globals::expansion_could_differ;
pub use globals::globals_for_prelude;
pub use globals::StaleObservation;
pub use globals::UnchangedWorkspace;
pub use globals::{
    expand_globs_reporting_external_links, expand_globs_with_excludes, retain_unignored,
};
pub use globals::{secret_provider_kinds, secret_provider_source, secret_spec};
pub use provider::SharedProvider;
pub(crate) use store::analysis_active;
pub use store::{
    with_active_store, ActionSecrets, AnalysisObservations, AnalysisStore, CachedToolCommand,
    CommandPolicy, DeclaredAction, DeclaredActionOperation, DeclaredArchiveEntry,
    DeclaredArchiveEntryKind, DeclaredArchiveFormat, DeclaredArgFile, DeclaredArgFileFormat,
    DeclaredCopyPathMode, DeclaredInputDiscovery, DeclaredLocalState, DeclaredPreparePathMode,
    DeclaredReadyOutput, LocalStateUse, Observation, ReceiptHostObservations, SecretCaching,
};
pub use transitive_set::{transitive_sets_available, Node, TransitiveSets};
pub(crate) use values::json_to_value;
/// If `value` is the canonical select-shape Map (`{ "select": { ... }
/// }`), return the inner branch map. Otherwise return `None`. The
/// resolution mechanism itself lives in the Starlark prelude so that
/// target-kind-specific configuration knowledge (which attributes
/// feed the configuration, which token names are recognised) stays
/// out of the Rust executor; this helper exists only so the graph
/// schema layer can flag selects on `configurable = False` attributes
/// before the prelude ever runs.
#[must_use]
pub fn select_branches(value: &AttrValue) -> Option<&BTreeMap<String, AttrValue>> {
    if let AttrValue::Map(map) = value {
        if map.len() == 1 {
            if let Some(AttrValue::Map(branches)) = map.get("select") {
                return Some(branches);
            }
        }
    }
    None
}

/// Whether `value` depends on the configuration: a select, or a concat
/// (`{ "concat": [...] }`) of lists and selects that `select() + ...`
/// writes.
#[must_use]
pub fn is_configured_value(value: &AttrValue) -> bool {
    select_branches(value).is_some()
        || matches!(value, AttrValue::Map(map)
            if map.len() == 1 && matches!(map.get("concat"), Some(AttrValue::List(_))))
}

#[cfg(test)]
mod tests;
