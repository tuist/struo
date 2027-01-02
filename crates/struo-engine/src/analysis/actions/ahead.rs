//! Starting a target's next remote actions while the outputs they read are
//! still downloading.
//!
//! The build reaches every action as usual and derives its key from the
//! installed files. It joins work started here only when that key names the
//! same remote action.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use anyhow::Result;
use struo_cas::CacheProvider;
use struo_core::{Action, ExecutedAhead, RemoteOutputs, SandboxMode, WorkspacePath};
use struo_frontend::analysis::DeclaredAction;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinSet;

use super::{action_mnemonic, lowering, remote_lookup, workspace_path, AvailableInput, Producers};

/// Actions whose outputs may be downloading ahead of the build at once.
const MAX_DOWNLOADING: usize = 4;
/// Actions one task considers before the build is asked again.
const MAX_ACTIONS: usize = 64;

struct Candidate {
    action: Action,
    clean_paths: Vec<WorkspacePath>,
    create_dirs: Vec<WorkspacePath>,
    label: struo_cas::request_metadata::ActionLabel,
}

/// Work started ahead for one target. Dropping it cancels what is running.
#[derive(Default)]
pub(super) struct Ahead {
    running: JoinSet<Vec<ExecutedAhead>>,
    finished: Vec<ExecutedAhead>,
}

pub(super) struct Upcoming<'a> {
    pub workspace: &'a Path,
    pub cache: &'a CacheProvider,
    pub producers: &'a Producers,
    pub sandbox: SandboxMode,
    pub target_id: &'a str,
    pub verb: &'a str,
    pub available_inputs: &'a BTreeMap<String, AvailableInput>,
}

impl Ahead {
    /// Start the actions in `pending` once every action of `batch`, which is
    /// about to run, has announced its outputs. A cached one announces
    /// nothing, and then the next action is probably cached too.
    pub fn follow(
        &mut self,
        upcoming: &Upcoming<'_>,
        batch: &[DeclaredAction],
        pending: &VecDeque<DeclaredAction>,
        mut announced: UnboundedReceiver<RemoteOutputs>,
    ) -> Result<()> {
        while let Some(done) = self.running.try_join_next() {
            self.finished.extend(done.unwrap_or_default());
        }
        if !self.running.is_empty() {
            return Ok(());
        }
        let candidates = candidates(upcoming, batch, pending)?;
        if candidates.is_empty() {
            return Ok(());
        }
        let (workspace, cache) = (upcoming.workspace.to_path_buf(), upcoming.cache.clone());
        let expected = batch.len();
        let work: futures::future::BoxFuture<'static, _> = Box::pin(async move {
            let mut started = Vec::<ExecutedAhead>::new();
            let mut known = RemoteOutputs::default();
            for _ in 0..expected {
                let Some(outputs) = announced.recv().await else {
                    return started;
                };
                known.merge(outputs);
            }
            // Polled here, so they progress while later actions execute.
            let mut downloads = JoinSet::new();
            for candidate in candidates {
                while downloads.len() >= MAX_DOWNLOADING {
                    downloads.join_next().await;
                }
                let run = struo_core::execute_ahead(
                    &candidate.action,
                    &workspace,
                    &cache,
                    &candidate.clean_paths,
                    &candidate.create_dirs,
                    &known,
                );
                match struo_cas::request_metadata::with_action(candidate.label, run).await {
                    Ok(Some(executed)) => {
                        downloads.spawn(executed.download());
                        let outputs = executed.outputs.clone();
                        started.push(executed);
                        let Some(outputs) = outputs else { break };
                        known.merge(outputs);
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::debug!(%error, "could not start the next action ahead");
                        break;
                    }
                }
            }
            while downloads.join_next().await.is_some() {}
            started
        });
        self.running.spawn(work);
        Ok(())
    }
}

fn candidates(
    upcoming: &Upcoming<'_>,
    batch: &[DeclaredAction],
    pending: &VecDeque<DeclaredAction>,
) -> Result<Vec<Candidate>> {
    let Some(execution) = upcoming.producers.execution_for(upcoming.target_id) else {
        return Ok(Vec::new());
    };
    if !remote_lookup::is_remote_execution_api(struo_core::Executor::from_binding(&execution)?)
        || upcoming.producers.workspace_target(upcoming.target_id)
        || !batch.iter().all(eligible)
    {
        return Ok(Vec::new());
    }
    // What an action that depends on every earlier one receives as inputs.
    let mut prior = upcoming
        .available_inputs
        .iter()
        .filter(|(_, input)| input.same_target)
        .map(|(path, _)| path.clone())
        .chain(batch.iter().flat_map(|action| action.outputs.clone()))
        .collect::<BTreeSet<_>>();
    let paths = |paths: &[String]| {
        paths
            .iter()
            .map(|path| workspace_path(path, "command setup path"))
            .collect::<Result<Vec<_>>>()
    };
    let mut candidates = Vec::new();
    for declared in pending
        .iter()
        .take(MAX_ACTIONS)
        .take_while(|action| eligible(action))
    {
        let mut action = lowering::lower_command(declared, None, upcoming.sandbox)?;
        if let Action::RunCommand { remote, inputs, .. } = &mut action {
            *remote = Some(Box::new(execution.clone()));
            if declared.depends_on_prior_actions {
                inputs.extend(
                    prior
                        .iter()
                        .map(|path| workspace_path(path, "prior action output"))
                        .collect::<Result<Vec<_>>>()?,
                );
                inputs.sort_by(|left, right| left.as_str().cmp(right.as_str()));
                inputs.dedup();
            }
        }
        candidates.push(Candidate {
            action,
            clean_paths: paths(&declared.clean_paths)?,
            create_dirs: paths(&declared.create_dirs)?,
            label: struo_cas::request_metadata::ActionLabel {
                mnemonic: action_mnemonic(
                    upcoming.target_id,
                    declared.identifier.as_deref().unwrap_or("<anonymous>"),
                    upcoming.verb,
                ),
                target: upcoming.target_id.to_string(),
            },
        });
        prior.extend(declared.outputs.iter().cloned());
    }
    Ok(candidates)
}

/// A cached command that needs nothing prepared on this machine.
fn eligible(declared: &DeclaredAction) -> bool {
    declared.cacheable
        && declared.operation.is_none()
        && declared.sandbox.as_deref() != Some("read-only-workspace")
        && declared.local_state.is_none()
        && declared.toolchain.is_none()
        && declared.arg_files.is_empty()
        && declared.secrets.is_empty()
        && !declared.inherit_parent_env
        && !declared.private_artifact_outputs
}
