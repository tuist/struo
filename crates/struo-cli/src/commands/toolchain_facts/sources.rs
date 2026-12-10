//! Where a refresh or check measures installations: this host, or a worker
//! of up to two executors, each with the image identity that tells whether
//! two sources can check each other.

use std::path::Path;

use anyhow::{Context, Result};
use struo_frontend::{HostProbe, InstallationProbe, ProducerRunner};

use super::actions::ActionRunner;
use super::executor::ExecutorProbe;

/// One place to measure and produce, with the identity of what runs there.
pub(super) struct Source<'a> {
    pub probe: &'a (dyn InstallationProbe + Sync),
    pub runner: &'a (dyn ProducerRunner + Sync),
    pub identity: String,
}

/// The sources a command opened, released by [`Opened::close`].
pub(super) struct Opened {
    host: Option<(HostProbe, ActionRunner)>,
    executors: Vec<(ExecutorProbe, ActionRunner)>,
}

impl Opened {
    /// Open each infrastructure in `executors`, and this host as well when
    /// `with_host` is set. `fresh` producer actions bypass the action cache.
    pub(super) fn open(
        workspace: &Path,
        executors: &[String],
        with_host: bool,
        fresh: bool,
    ) -> Result<Self> {
        let mut opened = Self {
            host: None,
            executors: Vec::with_capacity(executors.len()),
        };
        for name in executors {
            let probe = ExecutorProbe::open(workspace, name)?;
            let runner = ActionRunner::new(workspace, Some(probe.binding().clone()), fresh)
                .with_context(|| format!("preparing producer actions on `{name}`"))?;
            opened.executors.push((probe, runner));
        }
        if with_host {
            opened.host = Some((HostProbe, ActionRunner::new(workspace, None, fresh)?));
        }
        Ok(opened)
    }

    /// Every source, executors first, in the order they were named.
    pub(super) fn sources(&self) -> Vec<Source<'_>> {
        let executors = self.executors.iter().map(|(probe, runner)| Source {
            probe,
            runner,
            identity: probe.identity().to_string(),
        });
        let host = self.host.iter().map(|(probe, runner)| Source {
            probe,
            runner,
            identity: host_identity(),
        });
        executors.chain(host).collect()
    }

    /// Release every executor's worker.
    pub(super) fn close(self) {
        for (probe, _) in self.executors {
            if let Err(error) = probe.close() {
                tracing::warn!(error = %format!("{error:#}"), "failed to release the executor's worker after measuring toolchain facts");
            }
        }
    }
}

/// This machine and its OS build, the identity of a bare-metal source.
fn host_identity() -> String {
    use sysinfo::System;
    format!(
        "host {} running {} (kernel {})",
        System::host_name().unwrap_or_else(|_| "unknown".into()),
        System::long_os_version().unwrap_or_else(|_| std::env::consts::OS.into()),
        System::kernel_version().unwrap_or_else(|_| "unknown".into()),
    )
}
