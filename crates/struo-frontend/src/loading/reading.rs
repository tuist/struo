//! One command's reading of its workspace.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Mutex;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::MAX_ENTRIES;
use crate::Result;

tokio::task_local! {
    static READING: WorkspaceReading;
}

/// What loading records confirmed about the filesystem while one command read
/// its workspace.
///
/// A command validates several records in a row before it runs anything: the
/// one it just loaded, the one its derived graph was stored with, and the one
/// its settled graph was stored with. They state mostly the same things, such
/// as which manifests the workspace holds and which native projects a scan of
/// it finds. Inside a scope, a statement one record confirmed is not asked of
/// the filesystem again for the next record that makes it, so the command sees
/// the workspace as one reading of it would.
///
/// A scope must end, or `forget` what it holds, before the command runs
/// anything that can write what a record reads. Outside a scope every
/// validation asks the filesystem.
#[derive(Default)]
pub struct WorkspaceReading {
    confirmed: Mutex<HashSet<[u8; 32]>>,
}

impl WorkspaceReading {
    pub async fn scope<F: Future>(future: F) -> F::Output {
        READING.scope(Self::default(), future).await
    }

    /// Ask the filesystem again for everything the current scope confirmed.
    pub fn forget() {
        let _ = READING.try_with(|reading| reading.confirmed().clear());
    }

    fn confirmed(&self) -> std::sync::MutexGuard<'_, HashSet<[u8; 32]>> {
        self.confirmed.lock().expect("workspace reading lock")
    }
}

/// Run `check`, which asks the filesystem whether `statement` of `kind` holds,
/// unless the current reading already confirmed that exact statement.
pub(super) fn confirm(
    kind: &str,
    statement: &impl Serialize,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let Some(name) = statement_key(kind, statement) else {
        return check();
    };
    if READING.with(|reading| reading.confirmed().contains(&name)) {
        return Ok(());
    }
    check()?;
    remember(name);
    Ok(())
}

/// Record that the current reading just observed `statement` of `kind`
/// directly from the filesystem, so a later validation in the same scope
/// does not ask the filesystem again.
pub(super) fn note_confirmed(kind: &str, statement: &impl Serialize) {
    if let Some(name) = statement_key(kind, statement) {
        remember(name);
    }
}

fn statement_key(kind: &str, statement: &impl Serialize) -> Option<[u8; 32]> {
    READING
        .try_with(|_| {
            let mut hasher = Sha256::new();
            hasher.update(kind.as_bytes());
            hasher.update([0]);
            serde_json::to_writer(Hashed(&mut hasher), statement).ok()?;
            Some(<[u8; 32]>::from(hasher.finalize()))
        })
        .ok()
        .flatten()
}

fn remember(name: [u8; 32]) {
    let _ = READING.try_with(|reading| {
        let mut confirmed = reading.confirmed();
        if confirmed.len() < MAX_ENTRIES {
            confirmed.insert(name);
        }
    });
}

struct Hashed<'a>(&'a mut Sha256);

impl std::io::Write for Hashed<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::LoadingInputs;
    use super::*;

    fn recorded(root: &std::path::Path) -> LoadingInputs {
        let mut loading = LoadingInputs::default();
        loading
            .read_configuration(&root.join("struo.toml"))
            .unwrap();
        let scan = crate::workspace::load_workspace_scan_recorded(root, &mut loading).unwrap();
        let entries = crate::workspace::manifest_entries(root, &scan).unwrap();
        loading.record_manifests(root, &scan, &entries).unwrap();
        loading
    }

    #[tokio::test]
    async fn a_reading_asks_the_filesystem_once_for_what_records_share() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("struo.toml"), "").unwrap();
        let first = recorded(root);
        let same = recorded(root);

        WorkspaceReading::scope(async {
            first.validate_current().unwrap();
            // The reading holds what `first` confirmed, so a change is not
            // seen through a record that states the same things.
            std::fs::create_dir(root.join("package")).unwrap();
            std::fs::write(root.join("package/struo.toml"), "").unwrap();
            std::fs::write(root.join("struo.toml"), "[workspace]\n").unwrap();
            same.validate_current().unwrap();
            // A record that states what the workspace holds now is checked
            // against the filesystem, not against what the reading confirmed.
            recorded(root).validate_current().unwrap();
            WorkspaceReading::forget();
            assert!(same.validate_current().is_err());
        })
        .await;
    }

    #[tokio::test]
    async fn a_reading_never_confirms_what_the_filesystem_denied() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("struo.toml"), "").unwrap();
        let stale = recorded(root);
        std::fs::write(root.join("struo.toml"), "[workspace]\n").unwrap();
        let current = recorded(root);

        WorkspaceReading::scope(async {
            current.validate_current().unwrap();
            assert!(stale.validate_current().is_err());
            assert!(stale.validate_current().is_err());
        })
        .await;
        // Outside a scope nothing is shared.
        current.validate_current().unwrap();
        std::fs::write(root.join("struo.toml"), "").unwrap();
        assert!(current.validate_current().is_err());
        stale.validate_current().unwrap();
    }
}
