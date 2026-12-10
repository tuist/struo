//! Measuring installations on a worker of an executor, for
//! `struo edit refresh-toolchain-facts --executor`.
//!
//! One worker answers every call, so the installation a family accepts is
//! hashed on the machine that offered it.

use std::future::Future;
use std::path::Path;

use anyhow::{Context, Result};
use struo_core::toolchain_guard::{DigestRequest, MeasuredRoot, Root};
use struo_core::{GuardSession, Xdg};
use struo_frontend::InstallationProbe;
use tokio::runtime::Runtime;

pub(super) struct ExecutorProbe {
    name: String,
    remote: struo_core::RemoteExecution,
    session: Option<GuardSession>,
    /// Owned so a synchronous refresh can wait on the worker from inside
    /// the CLI's own runtime.
    runtime: Option<Runtime>,
}

impl ExecutorProbe {
    /// Claim a worker of infrastructure `name` and install the guard there.
    pub(super) fn open(workspace: &Path, name: &str) -> Result<Self> {
        let xdg = Xdg::from_env();
        let remote = crate::cache_provider::resolve_execution(workspace, &xdg, Some(name))
            .with_context(|| format!("resolving infrastructure `{name}`"))?;
        let cache = crate::cache_provider::resolve(workspace, &xdg)
            .context("resolving the cache the executor authenticates with")?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("starting a runtime for the executor")?;
        let session = blocking(&runtime, GuardSession::open(&remote, &cache))
            .with_context(|| format!("claiming a worker of infrastructure `{name}`"))?;
        Ok(Self {
            name: name.to_string(),
            remote,
            session: Some(session),
            runtime: Some(runtime),
        })
    }

    /// The image identity the executor declares for the claimed worker.
    pub(super) fn identity(&self) -> &str {
        self.session
            .as_ref()
            .map_or("released", GuardSession::image_identity)
    }

    /// The executor binding, for producer actions that run on its workers.
    pub(super) fn binding(&self) -> &struo_core::RemoteExecution {
        &self.remote
    }

    /// Release the worker.
    pub(super) fn close(mut self) -> Result<()> {
        self.release()
    }

    fn release(&mut self) -> Result<()> {
        let (Some(session), Some(runtime)) = (self.session.take(), self.runtime.as_ref()) else {
            return Ok(());
        };
        blocking(runtime, session.close()).context("releasing the executor's worker")
    }

    fn parts(&self) -> (&GuardSession, &Runtime) {
        (
            self.session
                .as_ref()
                .expect("the worker is held until close"),
            self.runtime.as_ref().expect("the runtime lives until drop"),
        )
    }
}

impl Drop for ExecutorProbe {
    fn drop(&mut self) {
        if let Err(error) = self.release() {
            tracing::warn!(error = %format!("{error:#}"), "failed to release the executor's worker");
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl InstallationProbe for ExecutorProbe {
    fn platform(&self) -> Option<&str> {
        self.session.as_ref().map(GuardSession::platform)
    }

    fn place(&self) -> String {
        format!("a worker of infrastructure `{}`", self.name)
    }

    fn survey(&self, roots: &[Root]) -> std::result::Result<Vec<MeasuredRoot>, String> {
        let (session, runtime) = self.parts();
        blocking(runtime, session.survey(roots)).map_err(|error| error.to_string())
    }

    fn digest(&self, installations: &[DigestRequest]) -> std::result::Result<Vec<String>, String> {
        let (session, runtime) = self.parts();
        blocking(runtime, session.digest(installations)).map_err(|error| error.to_string())
    }
}

/// Run `future` to completion on `runtime` from a thread of its own, which
/// works whether or not the caller is inside another runtime.
pub(super) fn blocking<T: Send>(runtime: &Runtime, future: impl Future<Output = T> + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| runtime.block_on(future))
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}
