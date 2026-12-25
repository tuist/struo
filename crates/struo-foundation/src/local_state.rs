use std::fs::{self, File};
use std::path::Path;

use anyhow::{ensure, Result};

pub mod lease;

pub use lease::{
    attach, exclusive_gate, inheritance, inheritance_scoped, lock_file, try_lock, KernelLease,
    WorkspaceExecutionLease,
};

pub fn directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => File::open(path.parent().unwrap())?.sync_all()?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::symlink_metadata(path)?.is_dir(),
                "managed path {} must be a real directory, not a symlink",
                path.display()
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Controls which local-state family leases a spawned command inherits.
#[derive(Debug, Clone, Default)]
pub enum LeaseInheritance {
    #[default]
    AllActive,
    Scoped(Option<std::sync::Weak<KernelLease>>),
}

/// Attach registered workspace and active family leases to a direct local
/// command. Call before spawning and drop the command builder before committing
/// state. Unregistered workspaces are unchanged. Trusted children must preserve
/// inherited descriptors for as long as they or their descendants can write.
pub fn inherit_workspace_execution_lease(
    workspace: &std::path::Path,
    command: &mut tokio::process::Command,
) -> std::io::Result<()> {
    attach(command, inheritance(workspace)?);
    Ok(())
}
