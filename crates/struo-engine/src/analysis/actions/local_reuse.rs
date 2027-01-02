use std::collections::BTreeMap;

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::analysis::{DeclaredAction, DeclaredLocalState};

use super::{lowering, readiness, DeclaredActionContext};

mod outputs;
mod timestamps;

pub(super) use outputs::{complete, uncompressed_capture};

/// Key a private action apart from stateless actions with the same inputs.
/// The key names no checkout, so other checkouts on this machine that reach
/// the same inputs reuse the result from the local tier.
pub(super) fn scope_action(declared: &mut DeclaredAction) -> Result<()> {
    declared.toolchain_identity = Some(
        Digest::of_bytes(&serde_json::to_vec(&(
            "struo.workspace-action.v3",
            &declared.toolchain_identity,
        ))?)
        .to_hex(),
    );
    Ok(())
}

/// The state of a command that also builds without it could not be used, and
/// nothing ran. The caller runs the command without it.
#[derive(Debug)]
pub(super) struct StateUnavailable;

impl std::fmt::Display for StateUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("local execution state is unavailable")
    }
}

/// Another process built the same step in its other form, with or without
/// state, while this one waited for the outputs. Nothing ran.
#[derive(Debug)]
pub(super) struct OtherFormBuilt;

impl std::fmt::Display for OtherFormBuilt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("another process built the same outputs")
    }
}

impl std::error::Error for OtherFormBuilt {}

pub(super) fn requires_state(declared: &DeclaredAction) -> bool {
    declared
        .local_state
        .as_ref()
        .is_some_and(|state| state.args.is_empty())
}

pub(super) async fn begin(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
) -> Result<Option<struo_core::LocalStateTransaction>> {
    let Some(state) = &declared.local_state else {
        return Ok(None);
    };
    let transaction = begin_state(context, state).await;
    if state.args.is_empty() {
        transaction.map(Some)
    } else {
        transaction.map(Some).context(StateUnavailable)
    }
}

async fn begin_state(
    context: &DeclaredActionContext<'_>,
    state: &DeclaredLocalState,
) -> Result<struo_core::LocalStateTransaction> {
    let manager = if state.args.is_empty() {
        context.producers.local_state()
    } else {
        context.producers.optional_state()
    }
    .context("local state requires [local_execution_state] enabled = true in struo.star")?;
    let begin = begin_managed(context.workspace, manager, state);
    let transaction = if state.args.is_empty() {
        begin.await?
    } else {
        tokio::select! {
            transaction = begin => transaction?,
            () = manager.held_by_leftover_warm_up(&state.path) => {
                anyhow::bail!("a command left by a warm-up that was killed still uses the state")
            }
        }
    };
    if let Some(directory) = &state.output_dir {
        transaction.link_outputs(&context.workspace.canonicalize()?.join(directory))?;
    }
    Ok(transaction)
}

pub(super) async fn begin_managed(
    workspace: &std::path::Path,
    manager: &struo_core::LocalExecutionState,
    state: &DeclaredLocalState,
) -> Result<struo_core::LocalStateTransaction> {
    let inputs = state
        .compatibility_inputs
        .iter()
        .map(|path| struo_core::digest_source_path(workspace, path).map(|digest| (path, digest)))
        .collect::<Result<Vec<_>, _>>()?;
    let compatibility =
        Digest::of_bytes(&serde_json::to_vec(&(&state.compatibility, inputs))?).to_hex();
    let transaction = manager
        .begin(
            &state.path,
            &compatibility,
            state.estimated_growth_bytes,
            state.portable,
        )
        .await?;
    timestamps::validate(workspace, state, &transaction)?;
    Ok(transaction)
}

pub(super) async fn execute(
    context: &DeclaredActionContext<'_>,
    action: &struo_core::Action,
    declared: &DeclaredAction,
    lease: struo_core::ExecutionPermit,
    state: Option<&struo_core::LocalStateTransaction>,
) -> Result<struo_cas::ActionResult> {
    let lease = lease.with_local_state_lease(state);
    #[cfg(target_os = "linux")]
    let publishing = lease.clone();
    #[cfg(target_os = "linux")]
    let staged = match state {
        // Only speed is lost without it.
        Some(state) => {
            stage_large_outputs(context, action, declared, state).unwrap_or_else(|error| {
                tracing::debug!(error = %format!("{error:#}"), "writing outputs in place");
                None
            })
        }
        None => None,
    };
    let mut execute: futures::future::BoxFuture<'_, Result<struo_cas::ActionResult>> =
        Box::pin(readiness::execute(context, action, declared, lease));
    // On a full disk, a command that can do without its state keeps running.
    let Some(state) = state.filter(|_| requires_state(declared)) else {
        let result = execute.await?;
        #[cfg(target_os = "linux")]
        if let Some(staged) = staged.filter(|_| result.exit_code == 0) {
            let outputs = declared.outputs.clone();
            let published = publishing
                .run_blocking(move || staged.publish(&outputs))
                .await?;
            if let Err(error) = published {
                return Err(
                    super::explain_missing_output(error, result.stderr, context.cache).await,
                );
            }
        }
        return Ok(result);
    };
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(200));
    loop {
        tokio::select! {
            result = &mut execute => return result,
            _ = interval.tick() => state.check_capacity()?,
        }
    }
}

/// Give the command an empty directory to write to when it would replace a
/// large output. Left alone are commands that may look for earlier files there,
/// and outputs that are read while the command still runs.
#[cfg(target_os = "linux")]
fn stage_large_outputs(
    context: &DeclaredActionContext<'_>,
    action: &struo_core::Action,
    declared: &DeclaredAction,
    state: &struo_core::LocalStateTransaction,
) -> Result<Option<struo_core::StagedOutputs>> {
    const LARGE: u64 = 64 * 1024 * 1024;
    let Some(directory) = declared
        .local_state
        .as_ref()
        .filter(|state| !state.args.is_empty())
        .and_then(|state| state.output_dir.as_deref())
    else {
        return Ok(None);
    };
    if declared.depends_on_prior_actions || !uncompressed_capture(context, action, declared)? {
        return Ok(None);
    }
    let moves = |path: &str| std::path::Path::new(path).parent() == Some(directory.as_ref());
    let is_read = |output: &str| {
        declared.inputs.iter().any(|input| {
            output
                .strip_prefix(input.trim_end_matches('/'))
                .is_some_and(|below| below.is_empty() || below.starts_with('/'))
        })
    };
    let mut outputs = declared.outputs.iter().filter(|output| moves(output));
    if outputs.clone().any(|output| is_read(output))
        || declared
            .ready_outputs
            .iter()
            .any(|ready| moves(&ready.path))
        || !outputs.any(|output| {
            context
                .workspace
                .join(output)
                .symlink_metadata()
                .is_ok_and(|file| file.is_file() && file.len() >= LARGE)
        })
    {
        return Ok(None);
    }
    let directory = context.workspace.canonicalize()?.join(directory);
    state.stage_outputs(&directory).map(Some)
}

/// Keep the state for the next run. A command that can do without it has
/// already built its result, so failing to keep the state only discards it.
pub(super) async fn commit(
    declared: &DeclaredAction,
    state: Option<struo_core::LocalStateTransaction>,
) -> Result<()> {
    let Some(state) = state else { return Ok(()) };
    match state.commit().await {
        Err(error) if !requires_state(declared) => {
            tracing::warn!(error = %format!("{error:#}"), "discarding local execution state");
            Ok(())
        }
        result => result,
    }
}

/// Keep the state of a command that ran without producing a usable result, when
/// the command says its state survives that.
pub(super) async fn commit_intact(
    declared: &DeclaredAction,
    state: Option<struo_core::LocalStateTransaction>,
    exit_code: i32,
) -> Result<()> {
    if declared
        .local_state
        .as_ref()
        .is_some_and(|state| state.intact_exit_codes.contains(&exit_code))
    {
        commit(declared, state).await?;
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
pub(super) async fn validate_inputs(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
    expected: Digest,
    lease: &struo_core::ExecutionPermit,
) -> Result<()> {
    let started = std::time::Instant::now();
    let mut generated = BTreeMap::new();
    for input in &declared.inputs {
        let mut candidate = input.as_str();
        loop {
            if let Some((path, value)) = context.available_inputs.get_key_value(candidate) {
                generated.insert(path, value);
            }
            let Some((parent, _)) = candidate.rsplit_once('/') else {
                break;
            };
            candidate = parent;
        }
        generated.extend(super::generated_input_children(
            context.available_inputs,
            input,
        ));
    }
    let generated_items = generated
        .into_iter()
        // In-place transformations consume the previous version. Check it
        // before execution, since the action replaces it on success.
        .filter(|(path, _)| !(declared.outputs.contains(path) && declared.inputs.contains(path)))
        .map(|(path, input)| (path.clone(), input.blob_digest))
        .collect::<Vec<_>>();
    let exclusive_lease = context.producers.has_exclusive_execution_lease();
    if generated_items.len() > 1 {
        let workspace = context.workspace.to_path_buf();
        let digest_cache = context.source_digest_cache.cloned();
        let identifier = context.identifier.to_owned();
        let failed = tokio::task::spawn_blocking(move || -> Option<String> {
            use std::sync::atomic::{AtomicUsize, Ordering};

            static ACTIVE_HELPERS: AtomicUsize = AtomicUsize::new(0);
            struct HelperReservation(usize);
            impl Drop for HelperReservation {
                fn drop(&mut self) {
                    if self.0 > 0 {
                        ACTIVE_HELPERS.fetch_sub(self.0, Ordering::AcqRel);
                    }
                }
            }

            let max_helpers = if generated_items.len() >= 8 {
                let cap = struo_frontend::analysis::analysis_resource_pool()
                    .limits()
                    .cpu_slots
                    .clamp(1, 8);
                let wanted = (generated_items.len() / 4).min(cap.saturating_sub(1));
                let mut granted = 0usize;
                while granted < wanted {
                    let prev = ACTIVE_HELPERS.load(Ordering::Acquire);
                    if prev >= cap {
                        break;
                    }
                    let take = (cap - prev).min(wanted - granted);
                    if ACTIVE_HELPERS
                        .compare_exchange(prev, prev + take, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                    {
                        granted += take;
                    }
                }
                granted
            } else {
                0
            };
            let _reservation = HelperReservation(max_helpers);

            let next = AtomicUsize::new(0);
            let failed = std::sync::Mutex::new(None::<String>);
            let run_worker = || loop {
                if failed.lock().expect("validate lock poisoned").is_some() {
                    return;
                }
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some((path, blob_digest)) = generated_items.get(idx) else {
                    return;
                };
                let ok = digest_cache.as_ref().map_or_else(
                    || {
                        struo_core::existing_output_matches_digest(
                            &workspace.join(path),
                            *blob_digest,
                        )
                    },
                    |cache| {
                        if exclusive_lease {
                            cache.verify_output_in_session(&workspace, path, *blob_digest)
                        } else {
                            cache.verify_output(&workspace, path, *blob_digest)
                        }
                    },
                );
                if !ok {
                    let mut slot = failed.lock().expect("validate lock poisoned");
                    if slot.is_none() {
                        *slot = Some(path.clone());
                    }
                    return;
                }
            };
            if max_helpers == 0 {
                run_worker();
            } else {
                std::thread::scope(|scope| {
                    for _ in 0..max_helpers {
                        scope.spawn(run_worker);
                    }
                    run_worker();
                });
            }
            failed.into_inner().expect("validate lock poisoned")
        })
        .await?;
        if let Some(path) = failed {
            anyhow::bail!(
                "generated input {path} changed during workspace action {identifier}; run the build again"
            );
        }
    } else if let Some((path, blob_digest)) = generated_items.first() {
        anyhow::ensure!(
            context.source_digest_cache.map_or_else(
                || struo_core::existing_output_matches_digest(
                    &context.workspace.join(path),
                    *blob_digest
                ),
                |cache| {
                    if exclusive_lease {
                        cache.verify_output_in_session(context.workspace, path, *blob_digest)
                    } else {
                        cache.verify_output(context.workspace, path, *blob_digest)
                    }
                },
            ),
            "generated input {path} changed during workspace action {}; run the build again",
            context.identifier
        );
    }
    let generated_ms = started.elapsed().as_millis();
    let fingerprint =
        struo_core::with_execution_permit(lease.clone(), async { input_digest(context, declared) })
            .await?;
    tracing::debug!(
        target = context.target_id,
        identifier = context.identifier,
        generated_ms,
        fingerprint_ms = started.elapsed().as_millis() - generated_ms,
        "revalidated workspace action inputs"
    );
    anyhow::ensure!(
        fingerprint == expected,
        "inputs changed during workspace action {}; run the build again",
        context.identifier
    );
    Ok(())
}

pub(super) fn before_execution(
    context: &DeclaredActionContext<'_>,
    declared: &DeclaredAction,
) -> Result<Digest> {
    for output in &declared.outputs {
        let Some(input) = context.available_inputs.get(output) else {
            continue;
        };
        if declared.inputs.contains(output) {
            anyhow::ensure!(
                struo_core::existing_output_matches_digest(
                    &context.workspace.join(output),
                    input.blob_digest,
                ),
                "generated input {output} changed before workspace action {}; run the build again",
                context.identifier
            );
        }
    }
    input_digest(context, declared)
}

fn input_digest(context: &DeclaredActionContext<'_>, declared: &DeclaredAction) -> Result<Digest> {
    let inherited =
        lowering::with_inherited_env(context.workspace, declared, struo_core::SandboxMode::Off)?;
    let fingerprint = lowering::compose_input_fingerprint_with_available(
        context.workspace,
        inherited.as_ref().unwrap_or(declared),
        context.module_source_digest,
        context.input_action_digests,
        context.available_inputs,
        None,
    )?;
    let sources = fingerprint
        .components
        .iter()
        .filter(|component| component.category == "source")
        .map(|component| (component.label.as_str(), component.digest))
        .collect::<BTreeMap<_, _>>();
    // The fresh baseline must still describe the key prepared before admission.
    // Discovered candidates are absent from that key and validated separately.
    for component in &context.input_fingerprint.components {
        if component.category == "source" {
            anyhow::ensure!(
                sources.get(component.label.as_str()) == Some(&component.digest),
                "inputs changed during workspace action {}; run the build again",
                context.identifier
            );
        }
    }
    Ok(fingerprint.input_digest)
}
