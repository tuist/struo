use anyhow::Result;

use super::super::lease::{lock_file, try_lock};
use super::super::records;
#[cfg(target_os = "linux")]
use super::StagedOutputs;
use super::{now, LocalStateTransaction};

impl LocalStateTransaction {
    /// Discard retained compiler data before starting any writers in this attempt.
    pub fn reset(&self) -> Result<()> {
        let path = self.state.data_path(&self.family);
        records::remove_data(&path)?;
        records::directory(&path)?;
        self.state
            .0
            .ledger
            .lock()
            .unwrap()
            .set_used(&self.family, 0);
        Ok(())
    }

    /// Make the family's output link lead to `directory`. Compilers record the
    /// output paths they were given, so state filled under one path is of no
    /// use under another. The link keeps the path and moves the files.
    #[cfg(unix)]
    pub fn link_outputs(&self, directory: &std::path::Path) -> Result<()> {
        let link = self.state.0.root.join("links").join(&self.family);
        std::os::unix::fs::symlink(directory, link)?;
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn link_outputs(&self, _directory: &std::path::Path) -> Result<()> {
        anyhow::bail!("local execution state requires Linux or macOS")
    }

    /// Make the family's output link lead to an empty directory instead of
    /// `directory`, until [`StagedOutputs`] is dropped.
    ///
    /// Renaming a file over an old one makes ext4 write the new contents to disk
    /// before the rename returns, which takes seconds for a large library.
    /// Creating a file and swapping it with the old one does not. Directories
    /// inside `directory` stay reachable, so only the files next to them move.
    #[cfg(target_os = "linux")]
    pub fn stage_outputs(&self, directory: &std::path::Path) -> Result<StagedOutputs> {
        let root = &self.state.0.root;
        let staged = StagedOutputs {
            link: root.join("links").join(&self.family),
            staging: root.join("staged").join(uuid::Uuid::new_v4().to_string()),
            directory: directory.to_owned(),
            workspace: self.state.0.workspace.clone(),
        };
        std::fs::create_dir(&staged.staging)?;
        let mut replaced = Vec::new();
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                std::os::unix::fs::symlink(entry.path(), staged.staging.join(entry.file_name()))?;
            } else {
                replaced.push(entry.path());
            }
        }
        staged.link_to(&staged.staging)?;
        // The new outputs fill memory faster when they can reuse what the old
        // ones hold. The files stay, in case the command fails. Linux would
        // first write a file changed moments ago to disk, which takes longer
        // than this saves.
        std::thread::spawn(move || {
            for path in replaced {
                let Ok(file) = std::fs::File::open(path) else {
                    continue;
                };
                let settled = file
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|time| time.elapsed().is_ok_and(|age| age.as_secs() >= 5));
                if settled {
                    let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::DontNeed);
                }
            }
        });
        Ok(staged)
    }

    /// Poll while writers run. Require free filesystem space for all outstanding
    /// growth estimates plus one percent of the configured budget as headroom.
    /// On failure the caller must cancel and reap writers, then drop this dirty
    /// attempt. This is an observation, not a quota or an OS disk reservation:
    /// writers and unrelated processes can consume space between checks.
    pub fn check_capacity(&self) -> Result<()> {
        let growth = self.state.0.ledger.lock().unwrap().reserved_growth();
        super::super::capacity::check(&self.state.0.root, growth, self.state.0.max_size)
    }

    /// Wait for inherited family leases to close, measure retained bytes and
    /// commit ready state. Drop command builders before calling this: their
    /// pre-exec hooks also retain leases. Other active commands in this workspace
    /// can conservatively delay commit because they inherit all active pins.
    pub fn commit(mut self) -> futures::future::BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            if let Some(lease) = &self.lease {
                lease.retire();
            }
            self.lease.take();
            let file = lock_file(&self.state.lock_path(&self.family))?;
            // The command's own copy of the lease usually closes right away.
            let mut pause = std::time::Duration::from_millis(1);
            loop {
                match try_lock(&file, true) {
                    Ok(()) => break,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error.into()),
                }
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(std::time::Duration::from_millis(25));
            }
            let (portable, state, family, record) = {
                // No detached blocking task can publish ready state after this future
                // is cancelled. There are no cancellation points after obtaining the pin.
                let mut ledger = self.state.0.ledger.lock().unwrap();
                let used = records::usage(&self.state.data_path(&self.family), 0)?;
                ledger.prepare_commit(&self.family, used);
                if let Err(error) = self.state.reserve(&mut ledger, &self.family, 0, false) {
                    records::remove_data(&self.state.data_path(&self.family))?;
                    ledger.remove(&self.family);
                    return Err(error);
                }
                self.record.ready = true;
                self.record.used = used;
                self.record.touched = now();
                if let Err(error) =
                    records::write(&self.state.record_path(&self.family), &self.record)
                {
                    self.record.ready = false;
                    let _ = records::write(&self.state.record_path(&self.family), &self.record);
                    return Err(error);
                }
                tracing::debug!(
                    family = self.family,
                    retained_bytes = used,
                    "local execution state ready"
                );
                (
                    self.portable,
                    self.state.clone(),
                    self.family.clone(),
                    self.record.clone(),
                )
            };
            drop(file);
            if portable {
                let _ = tokio::task::spawn_blocking(move || {
                    super::super::donors::record(&state, &family, &record);
                })
                .await;
            }
            Ok(())
        })
    }
}

#[cfg(target_os = "linux")]
impl StagedOutputs {
    /// Swap what the command wrote with what was there. A file is always the old
    /// one or the new one, also when this process is killed. Nothing moves when
    /// the command left out one of `outputs`, so the old one can't pass for it.
    pub fn publish(&self, outputs: &[String]) -> Result<()> {
        use rustix::fs::{renameat_with, RenameFlags, CWD};
        for output in outputs {
            let path = self.workspace.join(output);
            let Ok(below) = path.strip_prefix(&self.directory) else {
                continue;
            };
            if self.staging.join(below).symlink_metadata().is_err() {
                return Err(crate::Error::MissingOutput {
                    path: output.clone(),
                    stderr: None,
                }
                .into());
            }
        }
        for entry in std::fs::read_dir(&self.staging)? {
            let from = entry?.path();
            let to = self.directory.join(from.file_name().unwrap_or_default());
            if std::fs::read_link(&from).is_ok_and(|target| target == to) {
                continue;
            }
            if renameat_with(CWD, &from, CWD, &to, RenameFlags::EXCHANGE).is_err() {
                std::fs::rename(&from, &to)?;
            }
        }
        Ok(())
    }

    fn link_to(&self, directory: &std::path::Path) -> std::io::Result<()> {
        std::fs::remove_file(&self.link)?;
        std::os::unix::fs::symlink(directory, &self.link)
    }
}

#[cfg(target_os = "linux")]
impl Drop for StagedOutputs {
    fn drop(&mut self) {
        let _ = self.link_to(&self.directory);
    }
}

impl Drop for LocalStateTransaction {
    fn drop(&mut self) {
        if let Some(lease) = &self.lease {
            lease.retire();
        }
        self.state
            .0
            .ledger
            .lock()
            .unwrap()
            .finish_active(&self.family, self.record.ready);
        self.state.0.released.notify_waiters();
    }
}
