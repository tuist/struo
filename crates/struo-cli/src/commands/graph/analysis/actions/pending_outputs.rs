use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use struo_cas::ActionResult;
#[cfg(test)]
use struo_cas::CacheProvider;
use struo_frontend::analysis::DeclaredAction;

use super::super::materialization::PendingFootprint;
use super::{
    enclosing_available_output, AvailableInput, DeclaredActionsState, PendingResults, Repair,
};

#[cfg(test)]
#[path = "pending_reuse_tests.rs"]
mod reuse_tests;
#[cfg(test)]
#[path = "pending_outputs_tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct Restoration {
    pub(super) paths: BTreeSet<String>,
    ready: BTreeSet<String>,
}

fn overlaps(left: &str, right: &str) -> bool {
    Path::new(left).starts_with(right) || Path::new(right).starts_with(left)
}

#[cfg(test)]
pub(super) async fn restore(
    workspace: &Path,
    cache: &CacheProvider,
    pending: PendingResults<'_>,
    available: &BTreeMap<String, AvailableInput>,
    declared: &DeclaredAction,
    digests: Option<&super::SourceDigestCache>,
) -> Result<Restoration> {
    restore_with(
        workspace,
        pending,
        available,
        declared,
        |result| async move {
            match digests {
                Some(digests) => digests
                    .materialize_outputs(&result, workspace, cache, None)
                    .await
                    .map_err(anyhow::Error::from),
                None => struo_core::materialize_outputs(&result, workspace, cache)
                    .await
                    .map_err(anyhow::Error::from),
            }?;
            Ok(result)
        },
        || true,
    )
    .await
}

pub(super) async fn restore_admitted(
    repair: &Repair<'_>,
    pending: PendingResults<'_>,
    available: &BTreeMap<String, AvailableInput>,
    declared: &DeclaredAction,
) -> Result<Restoration> {
    restore_with(
        repair.workspace,
        pending,
        available,
        declared,
        |result| async move {
            repair.restore(&result).await?;
            Ok(result)
        },
        || !repair.has_repairs(),
    )
    .await
}

pub(super) async fn restore_batch(
    repair: &Repair<'_>,
    state: &mut DeclaredActionsState,
    batch: &[DeclaredAction],
) -> Result<()> {
    let mut footprint = None;
    for action in batch {
        let pending = state.pending();
        if !needs_restore(
            repair.workspace,
            pending,
            &state.available_inputs,
            action,
            &mut footprint,
        ) {
            continue;
        }
        // Restoring a prerequisite can change aliases, and recovery can rerun a producer.
        footprint = None;
        let restored = restore_admitted(repair, pending, &state.available_inputs, action).await?;
        mark_restored(state, &restored);
    }
    Ok(())
}

pub(super) fn uses_unmaterialized_inputs(
    available: &BTreeMap<String, AvailableInput>,
    action: &DeclaredAction,
) -> bool {
    action.inputs.iter().any(|path| {
        super::resolve_available_input(available, path).map_or_else(
            || {
                super::generated_input_children(available, path)
                    .any(|(_, input)| !input.materialized)
            },
            |input| !input.materialized,
        )
    })
}

fn needs_restore(
    workspace: &Path,
    pending: PendingResults<'_>,
    available: &BTreeMap<String, AvailableInput>,
    action: &DeclaredAction,
    footprint: &mut Option<PendingFootprint>,
) -> bool {
    let required = || {
        action
            .inputs
            .iter()
            .filter_map(|input| enclosing_available_output(available, input))
    };
    if required().any(|(_, input)| !input.materialized) {
        return true;
    }
    if pending.all().next().is_none() {
        return false;
    }
    if action.depends_on_prior_actions {
        return true;
    }
    let footprint = footprint.get_or_insert_with(|| {
        PendingFootprint::new(
            workspace,
            pending
                .all()
                .flat_map(|result| result.outputs.keys().map(String::as_str)),
        )
    });
    required().any(|(path, _)| !footprint.is_disjoint(workspace, path))
        || super::touched_paths(action)
            .into_iter()
            .any(|path| match path {
                super::TouchedPath::Replaced(path) => !footprint.is_disjoint(workspace, &path),
                super::TouchedPath::Created(path) => !footprint.allows_creation(workspace, &path),
            })
}

async fn restore_with<'a, F, W>(
    workspace: &Path,
    pending: PendingResults<'a>,
    available: &BTreeMap<String, AvailableInput>,
    declared: &DeclaredAction,
    restore: F,
    can_reuse: impl Fn() -> bool,
) -> Result<Restoration>
where
    F: Fn(Cow<'a, ActionResult>) -> W,
    W: std::future::Future<Output = Result<Cow<'a, ActionResult>>>,
{
    let required = declared
        .inputs
        .iter()
        .filter_map(|input| enclosing_available_output(available, input))
        .map(|(path, _)| path.clone())
        .collect::<BTreeSet<_>>();
    let prior = pending
        .all()
        .flat_map(|result| result.outputs.keys().cloned())
        .collect::<BTreeSet<_>>();
    let mutations = super::touched_paths(declared)
        .into_iter()
        .filter_map(|path| match path {
            super::TouchedPath::Replaced(path) => Some(path),
            super::TouchedPath::Created(path) => {
                super::super::materialization::creation_conflicts(workspace, &path, &prior)
                    .then_some(path)
            }
        })
        .collect::<BTreeSet<_>>();
    let unselected = prior
        .iter()
        .filter(|path| !required.iter().any(|input| overlaps(path, input)))
        .cloned()
        .collect::<BTreeSet<_>>();
    let all = declared.depends_on_prior_actions
        || !super::super::materialization::disjoint_paths(workspace, &prior, &mutations)
        || !super::super::materialization::disjoint_paths(workspace, &unselected, &required);
    let mut restored = BTreeSet::new();
    for result in pending.all() {
        let selected = |path: &str| all || required.iter().any(|input| overlaps(path, input));
        let result = if result.outputs.keys().all(|path| selected(path)) {
            Cow::Borrowed(result)
        } else {
            Cow::Owned(ActionResult {
                exit_code: result.exit_code,
                stdout: result.stdout,
                stderr: result.stderr,
                outputs: result
                    .outputs
                    .iter()
                    .filter(|(path, _)| selected(path))
                    .map(|(path, digest)| (path.clone(), *digest))
                    .collect(),
            })
        };
        if result.outputs.is_empty() {
            continue;
        }
        let result = restore(result).await?;
        extend_outputs(&mut restored, result);
    }
    let reusable = reusable_inputs(workspace, pending, available, &prior, &required);
    // Recovery can restore older inputs. Only omit the final ordered restore
    // when no repair ran and no remaining input can trigger another restore.
    let reusable = if all
        && (!can_reuse()
            || required
                .iter()
                .any(|path| !available[path].materialized && !reusable.contains(path)))
    {
        BTreeSet::new()
    } else {
        reusable
    };
    let outputs = required
        .iter()
        .filter(|path| !reusable.contains(*path))
        .cloned()
        .filter_map(|path| {
            let input = &available[&path];
            (!input.materialized).then_some((path, input.blob_digest))
        })
        .collect::<BTreeMap<_, _>>();
    if !outputs.is_empty() {
        let result = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs,
        };
        let result = restore(Cow::Owned(result)).await?;
        restored.retain(|path| {
            !result
                .outputs
                .keys()
                .any(|parent| path != parent && Path::new(path).starts_with(parent))
        });
        extend_outputs(&mut restored, result);
    }
    tracing::trace!(
        restored_outputs = restored.len(),
        prior_outputs = prior.len(),
        ordered = declared.depends_on_prior_actions,
        "materialized declared action prerequisites"
    );
    Ok(Restoration {
        ready: restored.union(&required).cloned().collect(),
        paths: restored,
    })
}

fn extend_outputs(restored: &mut BTreeSet<String>, result: Cow<'_, ActionResult>) {
    match result {
        Cow::Borrowed(result) => restored.extend(result.outputs.keys().cloned()),
        Cow::Owned(result) => restored.extend(result.outputs.into_keys()),
    }
}

fn reusable_inputs(
    workspace: &Path,
    pending: PendingResults<'_>,
    available: &BTreeMap<String, AvailableInput>,
    prior: &BTreeSet<String>,
    required: &BTreeSet<String>,
) -> BTreeSet<String> {
    let matching = required.iter().filter(|path| {
        pending
            .all()
            .filter_map(|result| result.outputs.get(*path))
            .next_back()
            == Some(&available[*path].blob_digest)
    });
    let barriers = prior.union(required).cloned().collect();
    super::super::materialization::independent_paths(
        workspace,
        &barriers,
        matching.map(String::as_str),
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

pub(super) fn mark_restored(state: &mut DeclaredActionsState, restored: &Restoration) {
    for path in &restored.ready {
        if let Some(input) = state.available_inputs.get_mut(path) {
            input.materialized = true;
        }
    }
    if restored.paths.is_empty() {
        return;
    }
    for result in state
        .cached_results
        .iter_mut()
        .chain(state.pending_intermediate.iter_mut())
    {
        result
            .outputs
            .retain(|path, _| !restored.paths.contains(path));
    }
    state
        .cached_results
        .retain(|result| !result.outputs.is_empty());
    state
        .pending_intermediate
        .retain(|result| !result.outputs.is_empty());
}
