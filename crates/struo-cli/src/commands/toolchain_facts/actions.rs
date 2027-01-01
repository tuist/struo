//! Running a family's producer actions for a refresh.
//!
//! Each producer action becomes an ordinary guarded command: no inputs, the
//! network denied, its standard output redirected into a declared output,
//! and the guard checking the evidence the refresh accepted. It runs through
//! the cached runner, so a result is reused only under the same evidence and
//! executor, and on an executor it runs on any worker whose installation has
//! those bytes.

use std::path::Path;

use anyhow::{Context, Result};
use struo_cas::CacheProvider;
use struo_core::{Action, NetworkPolicy, RemoteExecution, RunOpts, Runner, WorkspacePath, Xdg};
use struo_frontend::{FamilyFailure, ProducerAction, ProducerRunner};
use tokio::runtime::Runtime;

/// How long one producer action may run.
const TIMEOUT_MS: u64 = 10 * 60 * 1000;
/// The most output one producer action may return to the producer.
const OUTPUT_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum ProducerCache {
    Reuse,
    Refresh,
    Bypass,
}

pub(super) struct ActionRunner {
    runner: Runner,
    cache: CacheProvider,
    remote: Option<RemoteExecution>,
    policy: ProducerCache,
    /// Names this source's output directory, so two sources of one
    /// verification never write the same file.
    label: String,
    /// Owned so a synchronous refresh can wait on actions from inside the
    /// CLI's own runtime.
    runtime: Option<Runtime>,
}

impl ActionRunner {
    /// Run on this host, or on the executor `remote` binds.
    pub(super) fn new(
        workspace: &Path,
        remote: Option<RemoteExecution>,
        policy: ProducerCache,
    ) -> Result<Self> {
        let cache = crate::cache_provider::resolve(workspace, &Xdg::from_env())
            .context("resolving the cache for producer actions")?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .context("starting a runtime for producer actions")?;
        let label = remote
            .as_ref()
            .map_or_else(|| "host".to_string(), |remote| remote.provider.clone());
        Ok(Self {
            runner: Runner::with_cache(cache.clone(), workspace, RunOpts::default()),
            cache,
            remote,
            policy,
            label,
            runtime: Some(runtime),
        })
    }

    fn action(&self, declared: &ProducerAction) -> Result<(Action, WorkspacePath), FamilyFailure> {
        let output = WorkspacePath::try_from(format!(
            ".struo/out/toolchain-facts/{}/{}/{}.out",
            declared.instance, self.label, declared.name
        ))
        .map_err(|error| failure("toolchain_family_invalid", error.to_string()))?;
        let mut manifest = declared.manifest.clone();
        if declared.normalize {
            manifest.normalize = vec![output.as_str().into()];
        }
        let action = Action::RunCommand {
            argv: declared.argv.clone(),
            env: declared.env.clone(),
            cwd: None,
            input_digest: None,
            inputs: Vec::new(),
            outputs: vec![output.clone()],
            stdout_path: Some(Box::new(output.clone())),
            stderr_path: None,
            output_symlink_mode: struo_core::OutputSymlinkMode::default(),
            resources: struo_core::ResourceRequest::default(),
            sandbox: struo_core::SandboxMode::Off,
            network: NetworkPolicy::Deny,
            timeout_ms: Some(TIMEOUT_MS),
            success_exit_codes: vec![0],
            remote: self.remote.clone().map(Box::new),
            toolchain_guard: Some(Box::new(manifest)),
        };
        Ok((action, output))
    }

    async fn run_one(&self, declared: &ProducerAction) -> Result<String, FamilyFailure> {
        let (action, output) = self.action(declared)?;
        let result = match self.policy {
            ProducerCache::Bypass => self.runner.run_fresh(&action, false).await,
            ProducerCache::Refresh => self.runner.run_refresh(&action).await,
            ProducerCache::Reuse => self.runner.run(&action).await.map(|outcome| outcome.result),
        };
        let result = result.map_err(|error| {
            let code = match &error {
                struo_core::Error::ToolchainGuard { code, .. } => *code,
                struo_core::Error::ToolchainGuardUnavailable { .. } => {
                    "toolchain_guard_unavailable"
                }
                _ => "toolchain_producer_failed",
            };
            failure(
                code,
                format!("producer action `{}` failed: {error}", declared.name),
            )
        })?;
        if result.exit_code != 0 {
            let stderr = match result.stderr {
                Some(digest) => self
                    .cache
                    .read_blob_limited(&digest, 64 * 1024, true)
                    .await
                    .map_or_else(
                        |_| String::new(),
                        |(bytes, _)| String::from_utf8_lossy(&bytes).trim().to_string(),
                    ),
                None => String::new(),
            };
            return Err(failure(
                "toolchain_producer_failed",
                format!(
                    "producer action `{}` exited with status {}: {stderr}",
                    declared.name, result.exit_code
                ),
            ));
        }
        let path = output.resolve(self.runner.workspace_root());
        let bytes = tokio::fs::read(&path).await.map_err(|error| {
            failure(
                "toolchain_producer_failed",
                format!(
                    "reading the output of producer action `{}`: {error}",
                    declared.name
                ),
            )
        })?;
        if bytes.len() as u64 > OUTPUT_LIMIT {
            return Err(failure(
                "toolchain_producer_failed",
                format!(
                    "producer action `{}` printed more than {OUTPUT_LIMIT} bytes",
                    declared.name
                ),
            ));
        }
        String::from_utf8(bytes).map_err(|_| {
            failure(
                "toolchain_producer_failed",
                format!(
                    "producer action `{}` printed text that is not UTF-8",
                    declared.name
                ),
            )
        })
    }
}

impl ProducerRunner for ActionRunner {
    fn run(&self, actions: &[ProducerAction]) -> Result<Vec<String>, FamilyFailure> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        tracing::debug!(
            actions = actions.len(),
            executor = self
                .remote
                .as_ref()
                .map_or("host", |remote| remote.provider.as_str()),
            "running producer actions"
        );
        super::executor::blocking(
            self.runtime.as_ref().expect("the runtime lives until drop"),
            futures::future::try_join_all(actions.iter().map(|action| self.run_one(action))),
        )
    }
}

impl Drop for ActionRunner {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

fn failure(code: &'static str, message: String) -> FamilyFailure {
    FamilyFailure {
        code,
        message,
        repairs: Vec::new(),
    }
}
