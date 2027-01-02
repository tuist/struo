use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use anyhow::Result;
use struo_cas::ActionResult;
#[cfg(test)]
use struo_cas::CacheProvider;
use struo_frontend::analysis::DeclaredAction;

use super::super::materialization::PendingFootprint;
use super::{
    available_outputs_of, generated_input_children, AvailableInput, DeclaredActionsState,
    PendingResults, Repair,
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

/// The outputs to have on disk before `action` runs: the ones it declares, and
/// those of other targets at or under a path its command names.
pub(super) fn outputs_read_by<'a>(
    action: &'a DeclaredAction,
    available: &'a BTreeMap<String, AvailableInput>,
) -> BTreeMap<&'a String, &'a AvailableInput> {
    with_declared(named_outputs(action, available), action, available)
}

fn with_declared<'a>(
    mut outputs: BTreeMap<&'a String, &'a AvailableInput>,
    action: &'a DeclaredAction,
    available: &'a BTreeMap<String, AvailableInput>,
) -> BTreeMap<&'a String, &'a AvailableInput> {
    outputs.extend(
        action
            .inputs
            .iter()
            .flat_map(|input| available_outputs_of(available, input)),
    );
    outputs
}

/// Outputs of other targets at or under a path the command names. A search path
/// such as `-I .struo/out/lib` lets a compiler read files that the action never
/// declared, and it finds them whenever the target was built here.
fn named_outputs<'a>(
    action: &'a DeclaredAction,
    available: &'a BTreeMap<String, AvailableInput>,
) -> BTreeMap<&'a String, &'a AvailableInput> {
    // These sandboxes hide what the action does not declare.
    if matches!(action.sandbox.as_deref(), Some("inputs" | "copied-inputs")) {
        return BTreeMap::new();
    }
    action
        .argv
        .iter()
        .chain(action.arg_files.iter().flat_map(|file| file.args.iter()))
        .chain(action.env.values())
        .flat_map(|arg| named_output_paths(arg))
        .flat_map(|path| {
            available_outputs_of(available, path).chain(generated_input_children(available, path))
        })
        .filter(|(_, input)| !input.same_target)
        .collect()
}

/// Every path in `arg` that could be an output. A path can contain the
/// characters that separate it from what follows, so each place it could end
/// counts, up to a limit that keeps long scripts and path lists cheap.
fn named_output_paths(arg: &str) -> impl Iterator<Item = &str> {
    const ENDS_PER_PATH: usize = 8;
    arg.match_indices(".struo/out/").flat_map(|(start, root)| {
        let rest = &arg[start..];
        rest.match_indices(|c: char| c.is_whitespace() || ":;,=\"'()<>|&#`[]{}".contains(c))
            .map(|(end, _)| end)
            .chain([rest.len()])
            .take(ENDS_PER_PATH)
            .map(|end| rest[..end].trim_end_matches('/'))
            .filter(|path| path.len() > root.len())
    })
}

fn overlaps_set(set: &BTreeSet<String>, candidate: &str) -> bool {
    if set.contains(candidate) {
        return true;
    }
    let candidate_path = Path::new(candidate);
    if candidate_path
        .ancestors()
        .skip(1)
        .filter_map(Path::to_str)
        .any(|ancestor| set.contains(ancestor))
    {
        return true;
    }
    if candidate.is_empty() {
        return !set.is_empty();
    }
    let trimmed = candidate.trim_end_matches('/');
    let mut prefix = String::with_capacity(trimmed.len() + 1);
    prefix.push_str(trimmed);
    prefix.push('/');
    set.range::<str, _>((
        std::ops::Bound::Included(prefix.as_str()),
        std::ops::Bound::Unbounded,
    ))
    .next()
    .is_some_and(|descendant| descendant.starts_with(prefix.as_str()))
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

/// Whether running the batch would first put waiting outputs on disk.
pub(super) fn batch_needs_restore(
    workspace: &Path,
    state: &DeclaredActionsState,
    batch: &[DeclaredAction],
) -> bool {
    let mut footprint = None;
    batch.iter().any(|action| {
        needs_restore(
            workspace,
            state.pending(),
            &state.available_inputs,
            action,
            &mut footprint,
        )
    })
}

/// Whether the batch writes into a directory that waits to be put on disk.
/// Restoring the directory after such a write would drop what it wrote.
pub(super) fn batch_writes_into_waiting(
    workspace: &Path,
    state: &DeclaredActionsState,
    batch: &[DeclaredAction],
) -> bool {
    let waiting = state
        .pending()
        .all()
        .flat_map(|result| result.outputs.keys().cloned())
        .collect::<BTreeSet<_>>();
    let footprint = PendingFootprint::new(workspace, waiting.iter().map(String::as_str));
    batch.iter().any(|action| {
        super::touched_paths(action)
            .into_iter()
            .any(|path| match path {
                super::TouchedPath::Replaced(path) => {
                    !footprint.is_disjoint(workspace, &path)
                        && !output_replaces(&waiting, &action.outputs, &path)
                }
                super::TouchedPath::Created(path) => !footprint.allows_creation(workspace, &path),
            })
    })
}

/// Whether the waiting outputs that `path` overlaps are all at or under it, and
/// an output holds it. Reusing that output then forgets the ones it replaces.
fn output_replaces(waiting: &BTreeSet<String>, outputs: &[String], path: &str) -> bool {
    overlaps_set(waiting, path)
        && !Path::new(path)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .any(|ancestor| waiting.contains(ancestor))
        && outputs
            .iter()
            .any(|output| Path::new(path).starts_with(output))
}

pub(super) async fn restore_batch(
    repair: &Repair<'_>,
    state: &mut DeclaredActionsState,
    batch: Vec<&DeclaredAction>,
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

fn needs_restore(
    workspace: &Path,
    pending: PendingResults<'_>,
    available: &BTreeMap<String, AvailableInput>,
    action: &DeclaredAction,
    footprint: &mut Option<PendingFootprint>,
) -> bool {
    let required = outputs_read_by(action, available);
    if required.values().any(|input| !input.materialized) {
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
    required
        .keys()
        .any(|path| !footprint.is_disjoint(workspace, path))
        || super::touched_paths(action)
            .into_iter()
            .any(|path| match path {
                super::TouchedPath::Replaced(path) => !footprint.is_disjoint(workspace, &path),
                super::TouchedPath::Created(path) => !footprint.allows_creation(workspace, &path),
            })
}

#[allow(clippy::too_many_lines)]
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
    let named = named_outputs(declared, available);
    let inputs = declared
        .inputs
        .iter()
        .map(Path::new)
        .collect::<HashSet<_>>();
    let undeclared = named
        .iter()
        .filter(|(path, input)| {
            !input.materialized
                && !Path::new(path)
                    .ancestors()
                    .any(|path| inputs.contains(path))
        })
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    if !undeclared.is_empty() {
        tracing::debug!(
            action = declared.identifier.as_deref(),
            paths = ?undeclared,
            "restoring dependency outputs that the action names but does not declare"
        );
    }
    let required = with_declared(named, declared, available)
        .into_keys()
        .cloned()
        .collect::<BTreeSet<_>>();
    let prior = pending
        .all()
        .flat_map(|result| result.outputs.keys().cloned())
        .collect::<BTreeSet<_>>();
    let all = if prior.is_empty() {
        declared.depends_on_prior_actions
    } else if declared.depends_on_prior_actions {
        true
    } else {
        let prior_footprint = PendingFootprint::new(workspace, prior.iter().map(String::as_str));
        let mutation_conflict = super::touched_paths(declared)
            .into_iter()
            .any(|path| match path {
                super::TouchedPath::Replaced(path) => {
                    !prior_footprint.is_disjoint(workspace, &path)
                }
                super::TouchedPath::Created(path) => {
                    !prior_footprint.allows_creation(workspace, &path)
                }
            });
        if mutation_conflict {
            true
        } else {
            let unselected = prior
                .iter()
                .filter(|path| !overlaps_set(&required, path))
                .cloned()
                .collect::<BTreeSet<_>>();
            !super::super::materialization::disjoint_paths(workspace, &unselected, &required)
        }
    };
    let mut restored = BTreeSet::new();
    for result in pending.all() {
        let selected = |path: &str| all || overlaps_set(&required, path);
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
    let outputs = super::outputs_to_restore(
        required.iter().map(|path| (path, &available[path])),
        |path| reusable.contains(path),
    );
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
