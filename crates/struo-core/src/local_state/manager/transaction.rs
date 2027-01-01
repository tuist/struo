use anyhow::Result;

use super::super::lease::{lock_file, try_lock};
use super::super::records;
use super::{now, LocalStateTransaction, ReplacedOutputs};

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

    /// Move the files the command is about to write out of its way.
    ///
    /// Replacing a file makes ext4 write the new contents to disk before the
    /// rename returns, which takes seconds for a large library. Creating one
    /// does not. A file that can't be moved stays where it is.
    pub fn set_outputs_aside(
        &self,
        outputs: impl IntoIterator<Item = std::path::PathBuf>,
    ) -> ReplacedOutputs {
        let directory = self.state.0.root.join("replaced");
        ReplacedOutputs(
            outputs
                .into_iter()
                .filter(|output| output.symlink_metadata().is_ok_and(|file| file.is_file()))
                .filter_map(|output| {
                    let aside = directory.join(uuid::Uuid::new_v4().to_string());
                    std::fs::rename(&output, &aside).ok()?;
                    Some((output, aside))
                })
                .collect(),
        )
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
            loop {
                match try_lock(&file, true) {
                    Ok(()) => break,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error.into()),
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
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

impl ReplacedOutputs {
    /// Put back what the command did not write, then remove the rest without
    /// waiting for it.
    pub fn settle(mut self) {
        self.put_back();
        tokio::task::spawn_blocking(move || drop(self));
    }

    fn put_back(&mut self) {
        self.0.retain(|(output, aside)| {
            let missing = output
                .symlink_metadata()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
            !(missing && std::fs::rename(aside, output).is_ok())
        });
    }
}

impl Drop for ReplacedOutputs {
    fn drop(&mut self) {
        self.put_back();
        for (_, aside) in &self.0 {
            let _ = std::fs::remove_file(aside);
        }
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
