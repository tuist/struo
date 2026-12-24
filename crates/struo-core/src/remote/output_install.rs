use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::remote::path::{Directory, Parent};
use crate::remote::PhasePermit;
use crate::{Error, RemoteIoLimits, Result, WorkspacePath};

mod lock;
mod private;
pub use private::import as import_private_outputs;
#[cfg(target_os = "linux")]
pub use private::import_before as import_private_outputs_before;
pub use private::import_with_receipts as import_workspace_private_outputs;
mod publish;
mod snapshots;
pub(crate) use snapshots::restore as restore_output_snapshots;
#[cfg(all(test, any(target_os = "linux", target_vendor = "apple")))]
mod tests;
#[cfg(all(test, not(any(target_os = "linux", target_vendor = "apple"))))]
mod unsupported;

type CleanupFailure = Box<dyn FnOnce(&std::io::Error) + Send + Sync>;
type CheckedCleanup = (PhasePermit, CleanupFailure);

struct StagingRoot {
    path: PathBuf,
    parent: Option<Parent>,
    checked: Option<CheckedCleanup>,
}

pub struct OutputStaging {
    root: PathBuf,
    files: PathBuf,
    cleanup: StagingRoot,
    #[cfg(test)]
    after_preflight: Option<Box<dyn FnOnce() + Send + Sync>>,
    files_dir: Directory,
    backup_dir: Directory,
    workspace_dir: Directory,
    limits: RemoteIoLimits,
    directory_modes: BTreeMap<PathBuf, u32>,
    captured: bool,
}

impl OutputStaging {
    pub fn create(workspace_root: &Path) -> Result<Self> {
        Self::create_limited(workspace_root, RemoteIoLimits::default())
    }

    pub fn create_limited(workspace_root: &Path, limits: RemoteIoLimits) -> Result<Self> {
        Self::create_with_cleanup(workspace_root, limits, None)
    }

    fn create_with_cleanup(
        workspace_root: &Path,
        limits: RemoteIoLimits,
        checked: Option<CheckedCleanup>,
    ) -> Result<Self> {
        let parent = workspace_root.join(".struo/tmp");
        let workspace_dir = Directory::open(workspace_root)
            .map_err(|source| host_error("open_remote_output_workspace", workspace_root, source))?;
        let parent_dir = workspace_dir
            .descend(Path::new(".struo/tmp"), true)
            .map_err(|source| {
                host_error(
                    "create_remote_output_staging",
                    Path::new(".struo/tmp"),
                    source,
                )
            })?;
        for attempt in 0..100 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let name = PathBuf::from(format!(
                "remote-output-{}-{nanos}-{attempt}",
                std::process::id()
            ));
            let root = parent.join(&name);
            let root_parent = parent_dir
                .parent(&name, false)
                .map_err(|source| host_error("create_remote_output_staging", &name, source))?;
            match parent_dir.mkdir(&name) {
                Ok(()) => {
                    let cleanup = StagingRoot {
                        path: root.clone(),
                        parent: Some(root_parent),
                        checked,
                    };
                    let files = root.join("files");
                    let root_dir = parent_dir.descend(&name, false).map_err(|source| {
                        host_error("create_remote_output_staging", &name, source)
                    })?;
                    let files_dir =
                        root_dir
                            .descend(Path::new("files"), true)
                            .map_err(|source| {
                                host_error(
                                    "create_remote_output_staging",
                                    Path::new("files"),
                                    source,
                                )
                            })?;
                    #[cfg(all(test, any(target_os = "linux", target_vendor = "apple")))]
                    tests::fail_backup_creation()?;
                    let backup_dir =
                        root_dir
                            .descend(Path::new("backup"), true)
                            .map_err(|source| {
                                host_error(
                                    "create_remote_output_staging",
                                    Path::new("backup"),
                                    source,
                                )
                            })?;
                    return Ok(Self {
                        root,
                        files,
                        cleanup,
                        #[cfg(test)]
                        after_preflight: None,
                        files_dir,
                        backup_dir,
                        workspace_dir,
                        limits,
                        directory_modes: BTreeMap::new(),
                        captured: false,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(source) => {
                    return Err(host_error(
                        "create_remote_output_staging",
                        Path::new(".struo/tmp"),
                        source,
                    ));
                }
            }
        }
        Err(host_error(
            "create_remote_output_staging",
            Path::new(".struo/tmp"),
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "could not allocate a unique remote output staging directory",
            ),
        ))
    }

    pub fn files(&self) -> &Path {
        &self.files
    }

    pub fn files_directory(&self) -> &Directory {
        &self.files_dir
    }

    pub fn set_directory_modes(&mut self, modes: BTreeMap<PathBuf, u32>) {
        self.directory_modes = modes;
    }

    pub async fn install(self, outputs: &[WorkspacePath], workspace_root: &Path) -> Result<()> {
        self.install_admitted(outputs, workspace_root, PhasePermit::default())
            .await
    }

    pub async fn install_admitted(
        self,
        outputs: &[WorkspacePath],
        _workspace_root: &Path,
        lease: PhasePermit,
    ) -> Result<()> {
        self.install_before(outputs, lease, None).await
    }

    pub async fn install_before(
        self,
        outputs: &[WorkspacePath],
        lease: PhasePermit,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<()> {
        let outputs = outputs.to_vec();
        let (interest, observer) = tokio::sync::oneshot::channel::<()>();
        let result = tokio::task::spawn_blocking(move || {
            let _lease = lease;
            let mut staging = self;
            let check = || {
                if deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
                    return Err(host_error(
                        "install_remote_outputs",
                        Path::new(".struo/tmp"),
                        std::io::ErrorKind::TimedOut.into(),
                    ));
                }
                if interest.is_closed() {
                    return Err(host_error(
                        "install_remote_outputs",
                        Path::new(".struo/tmp"),
                        std::io::ErrorKind::Interrupted.into(),
                    ));
                }
                Ok(())
            };
            #[cfg(test)]
            let after_preflight = staging.after_preflight.take();
            let result = lock::with_output_lock(&staging.workspace_dir, check, || {
                publish::install_outputs(
                    &staging.files_dir,
                    &staging.backup_dir,
                    &staging.workspace_dir,
                    &outputs,
                    staging.limits,
                    &staging.directory_modes,
                    staging.captured,
                    || {
                        #[cfg(test)]
                        if let Some(pause) = after_preflight {
                            pause();
                        }
                        check()
                    },
                )
            });
            if staging.cleanup.checked.is_some() {
                staging.cleanup.remove().map_err(|source| {
                    host_error("remove_remote_output_staging", &staging.root, source)
                })?;
            }
            result
        })
        .await
        .map_err(|source| {
            host_error(
                "install_remote_outputs",
                Path::new(".struo/tmp"),
                std::io::Error::other(source.to_string()),
            )
        })?;
        drop(observer);
        result
    }
}

impl StagingRoot {
    fn remove(&mut self) -> std::io::Result<()> {
        let Some(parent) = self.parent.take() else {
            return Ok(());
        };
        let result = parent.remove();
        if let Err(error) = &result {
            if let Some((phase, on_failure)) = self.checked.take() {
                // Keep the disk reservation while the failed staging tree remains.
                // The callback quarantines the worker without leaking its drain registration.
                std::mem::forget(phase.staging);
                on_failure(error);
            }
        }
        result
    }
}

impl Drop for StagingRoot {
    fn drop(&mut self) {
        if let Err(error) = self.remove() {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %self.path.display(), %error, "failed to remove remote output staging directory");
            }
        }
    }
}

fn host_error(action: &'static str, path: &Path, source: std::io::Error) -> Error {
    Error::FileAction {
        action,
        path: path.display().to_string(),
        source,
    }
}
