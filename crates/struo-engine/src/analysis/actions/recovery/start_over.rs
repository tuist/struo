//! What a build remembers so that it can start over.
//!
//! A build counts on dependencies that an earlier one left in the cache
//! without asking the cache about them. When it has to read one that is gone,
//! nothing in this build knows how to make it, so the build starts over and
//! looks every dependency up. That is the same as failing and building again:
//! the second run repeats every step whose result was not stored, because later
//! steps can depend on what it left on disk.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::sync::watch;

use super::{lock, LookupNeeded, Producers};

#[derive(Default)]
pub(super) struct FirstRun {
    over: AtomicBool,
    started: Mutex<HashSet<String>>,
    reported: Mutex<HashSet<String>>,
    /// Whether the dependencies this run builds on are unchanged, once known.
    checked: Mutex<Option<watch::Receiver<Option<bool>>>>,
}

impl Producers {
    /// The same producers, for one build that may or may not start over.
    pub(in crate::analysis) fn for_build(&self, may_start_over: bool) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            first_run: may_start_over.then(Arc::default),
        }
    }

    pub(in crate::analysis) fn may_start_over(&self) -> bool {
        self.first_run
            .as_ref()
            .is_some_and(|run| !run.over.load(Ordering::SeqCst))
    }

    /// Say that this run starts before its dependencies were checked. Send the
    /// answer to what this returns. `None` when the run can't start over.
    pub(in crate::analysis) fn start_unchecked(&self) -> Option<watch::Sender<Option<bool>>> {
        let run = self.first_run.as_ref().filter(|_| self.may_start_over())?;
        let (answer, checked) = watch::channel(None);
        *lock(&run.checked) = Some(checked);
        Some(answer)
    }

    /// Wait until the dependencies were checked. Fails, so that the build
    /// starts over, when one changed.
    pub(in crate::analysis) async fn dependencies_checked(&self) -> Result<()> {
        let Some(run) = self.first_run.as_ref().filter(|_| self.may_start_over()) else {
            return Ok(());
        };
        let Some(mut checked) = lock(&run.checked).clone() else {
            return Ok(());
        };
        let unchanged = checked
            .wait_for(Option::is_some)
            .await
            .is_ok_and(|answer| *answer == Some(true));
        if unchanged {
            return Ok(());
        }
        Err(LookupNeeded("a dependency changed since the last build".to_string()).into())
    }

    /// Stop what outlived the tasks of this build and forget the repairs that
    /// a lookup may help. Call it once those tasks have ended.
    pub(in crate::analysis) async fn start_over(&self) {
        let Some(run) = &self.first_run else {
            return;
        };
        // A repair can be waiting for what an open machine reserved.
        self.inner.machines.stop_all().await;
        // Repairs run on their own, and one that is still running could
        // replace what the next run writes. They can start others.
        loop {
            let unfinished = lock(&self.inner.repairs)
                .values()
                .filter(|repair| repair.peek().is_none())
                .cloned()
                .collect::<Vec<_>>();
            if unfinished.is_empty() {
                break;
            }
            futures::future::join_all(unfinished).await;
        }
        lock(&self.inner.repairs).retain(|_, repair| {
            let forget = repair
                .peek()
                .and_then(|outcome| outcome.as_ref().err())
                .is_some_and(|failure| failure.lookup_may_recover);
            if forget {
                self.inner.remaining.fetch_add(1, Ordering::SeqCst);
            }
            !forget
        });
        // The next run changes the disk again, so what this one learned about it
        // no longer holds.
        lock(&self.inner.verified_outputs).clear();
        lock(&self.inner.uncached).clear();
        lock(&self.inner.written).clear();
        // A command whose result came from another machine may run here now.
        self.restored().clear();
        // Every action whose result was not stored runs again, and a source
        // that changed under the first run may hold still for the next.
        lock(&self.inner.unkeyed).clear();
        run.over.store(true, Ordering::SeqCst);
    }

    pub(in crate::analysis) fn note_started(&self, target_id: &str) {
        if let Some(run) = self.first_run.as_ref().filter(|_| self.may_start_over()) {
            lock(&run.started).insert(target_id.to_string());
        }
    }

    pub(in crate::analysis) fn note_reported(&self, target_id: &str) {
        if let Some(run) = self.first_run.as_ref().filter(|_| self.may_start_over()) {
            lock(&run.reported).insert(target_id.to_string());
        }
    }

    /// Whether the first run announced a target that it then stopped.
    pub(in crate::analysis) fn already_started(&self, target_id: &str) -> bool {
        self.first_run.as_ref().is_some_and(|run| {
            run.over.load(Ordering::SeqCst) && lock(&run.started).contains(target_id)
        })
    }

    /// Whether the first run reported how a target ended.
    pub(in crate::analysis) fn already_reported(&self, target_id: &str) -> bool {
        self.first_run.as_ref().is_some_and(|run| {
            run.over.load(Ordering::SeqCst) && lock(&run.reported).contains(target_id)
        })
    }
}
