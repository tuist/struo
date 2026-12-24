//! Outputs an execution service holds, known before their bytes arrive.
//!
//! The service names an action's outputs by digest as soon as the action
//! finishes. That is all the next remote action needs to start, so a caller
//! that knows what runs next can start it while these outputs download.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};

use struo_cas::{reapi, AheadDownload, AheadExecution, CacheProvider};

use crate::{Action, Result, WorkspacePath};

tokio::task_local! {
    static EXECUTED: tokio::sync::mpsc::UnboundedSender<RemoteOutputs>;
}

/// Files and directories of remote outputs, by workspace path.
#[derive(Debug, Clone, Default)]
pub struct RemoteOutputs {
    pub(super) roots: BTreeSet<PathBuf>,
    pub(super) files: BTreeMap<PathBuf, (reapi::Digest, bool)>,
    pub(super) directories: BTreeSet<PathBuf>,
}

impl RemoteOutputs {
    /// Add outputs of a later action, which replace what they overlap.
    pub fn merge(&mut self, later: Self) {
        let kept = |path: &PathBuf| {
            !later
                .roots
                .iter()
                .any(|root| path.starts_with(root) || root.starts_with(path))
        };
        self.roots.retain(kept);
        self.files.retain(|path, _| kept(path));
        self.directories.retain(kept);
        self.roots.extend(later.roots);
        self.files.extend(later.files);
        self.directories.extend(later.directories);
    }

    /// Whether `path` is one of these outputs or inside one.
    pub(super) fn contains(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }

    /// Whether one of these outputs lies inside the directory `path`, whose
    /// other contents only the workspace knows.
    pub(super) fn within(&self, path: &Path) -> bool {
        !self.contains(path) && self.roots.iter().any(|root| root.starts_with(path))
    }
}

/// An action that ran ahead of the build. Dropping it releases what the build
/// has not joined yet.
#[derive(Debug, Clone)]
pub struct ExecutedAhead {
    /// What a later action can read, or `None` when the action failed or its
    /// outputs can only be read once installed.
    pub outputs: Option<RemoteOutputs>,
    pub(super) _execution: AheadExecution,
    pub(super) downloads: Vec<AheadDownload>,
}

impl ExecutedAhead {
    /// Finishes once the action's outputs and logs are in the local store.
    pub fn download(&self) -> impl Future<Output = ()> + Send + 'static {
        let downloads = self.downloads.clone();
        async move {
            futures::future::join_all(downloads).await;
        }
    }
}

/// Run `operation`, sending the outputs of each successful remote action it
/// executes as soon as the service names them.
pub async fn with_remote_outputs<T>(
    outputs: tokio::sync::mpsc::UnboundedSender<RemoteOutputs>,
    operation: impl Future<Output = T>,
) -> T {
    EXECUTED.scope(outputs, operation).await
}

pub(super) fn announce(outputs: impl FnOnce() -> Option<RemoteOutputs>) {
    let _ = EXECUTED.try_with(|sender| {
        if sender.is_closed() {
            return;
        }
        if let Some(outputs) = outputs() {
            let _ = sender.send(outputs);
        }
    });
}

/// Run a cacheable remote command before the build reaches it, reading the
/// inputs in `known` from the execution service instead of the workspace.
///
/// The build joins the run only when it derives the same action from the files
/// it installed, so a wrong guess costs an execution and never a result.
/// Returns `None` when the action did not run ahead.
pub fn execute_ahead<'a>(
    action: &'a Action,
    workspace: &'a Path,
    cache: &'a CacheProvider,
    clean_paths: &'a [WorkspacePath],
    create_dirs: &'a [WorkspacePath],
    known: &'a RemoteOutputs,
) -> futures::future::BoxFuture<'a, Result<Option<ExecutedAhead>>> {
    Box::pin(async move {
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        {
            let setup = super::CommandFilesystemSetup {
                clean_paths,
                create_dirs,
                ..Default::default()
            };
            futures::FutureExt::boxed(super::tuist::execute_ahead(
                action, workspace, cache, setup, known,
            ))
            .await
        }
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        {
            let _ = (action, workspace, cache, clean_paths, create_dirs, known);
            Ok(None)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_outputs_replace_what_they_overlap() {
        let outputs = |root: &str, files: &[&str]| RemoteOutputs {
            roots: [root.into()].into(),
            files: files
                .iter()
                .map(|file| (file.into(), (reapi::Digest::default(), false)))
                .collect(),
            directories: BTreeSet::new(),
        };
        let mut known = outputs("out/tree", &["out/tree/a", "out/tree/b"]);
        known.merge(outputs("out/tree2", &["out/tree2"]));
        known.merge(outputs("out/tree", &["out/tree/c"]));
        assert_eq!(
            known.files.keys().collect::<Vec<_>>(),
            [Path::new("out/tree/c"), Path::new("out/tree2")]
        );
        assert!(known.contains(Path::new("out/tree/c")));
        assert!(!known.contains(Path::new("out/tree3")));
        assert!(known.within(Path::new("out")));
        assert!(!known.within(Path::new("out/tree")));
    }
}
