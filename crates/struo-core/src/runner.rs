//! Cache-aware action execution.
//!
//! This module owns the execution lifecycle around an [`Action`]: check
//! the action cache, acquire resource permits for misses, run locally or
//! remotely, restore declared outputs on hits, and write fresh results
//! back to the configured cache.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use struo_cas::{ActionResult, CacheProvider, Cas, Digest};
use tracing::{debug, instrument, warn};

use crate::stream::ActionOutputObserver;
use crate::{
    execute, outputs, Action, Executor, ExecutorResources, ResourceLimits, ResourcePool, Result,
};

static DEFAULT_LIMITS: LazyLock<ResourceLimits> = LazyLock::new(ResourceLimits::default);

mod observation_lock;

/// Whether a result came from cache or fresh execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheState {
    Hit,
    Miss,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    /// Digest of the action that produced or looked up this result.
    pub action: Digest,
    /// Process result and declared output digests.
    pub result: ActionResult,
    /// Whether the result came from cache or fresh execution.
    pub cache: CacheState,
}

/// Caller-controlled policy for execution.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunOpts {
    /// If true, non-zero-exit results are written to the cache. Off by
    /// default - a transient infra failure (OOM, disk full, network
    /// blip) shouldn't become a permanent cached failure.
    pub cache_failures: bool,
}

/// Bounded async executor.
///
/// A `Runner` admits local compute and remote client work through shared
/// [`ExecutorResources`]. Local processes and micro-VMs use the same host
/// budget. Hosted requests use a separate concurrency quota and reserve host
/// client memory, not their guest CPU or memory estimates. Clones share budgets.
#[derive(Clone)]
pub struct Runner {
    cache: CacheProvider,
    workspace_root: PathBuf,
    opts: RunOpts,
    pub(crate) resources: ExecutorResources,
    transfer_slot: Option<Arc<crate::TransferSlot>>,
    keyed_sources: Arc<[(String, Digest)]>,
}

impl Runner {
    /// Prepare a command path without capturing unrelated directory contents.
    pub fn prepare_path_admitted<'a>(
        path: &'a crate::WorkspacePath,
        mode: crate::PreparePathMode,
        workspace_root: &'a Path,
        lease: crate::ExecutionPermit,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(
            async move { execute::prepare_path(path, mode, workspace_root, Some(&lease)).await },
        )
    }

    /// Validate workspace-private report policy before preparing graph prerequisites.
    pub fn validate_workspace_private_artifacts(
        action: &Action,
        clean_paths: &[crate::WorkspacePath],
        create_dirs: &[crate::WorkspacePath],
        limits: &std::collections::BTreeMap<crate::WorkspacePath, u32>,
    ) -> Result<()> {
        crate::local::validate_workspace_artifacts(
            action,
            crate::remote::CommandFilesystemSetup {
                clean_paths,
                create_dirs,
                post_setup_inputs: &[],
                inline_files: &[],
            },
            limits,
        )
    }

    /// Execute a caller-admitted command with explicit workspace setup.
    /// Graph callers must include setup in their own command/cache identity.
    /// Docker applies it after staging inputs; native unsandboxed execution
    /// applies it to the host workspace. Other adapters fail closed.
    /// Docker restores `post_setup_inputs` after cleanup, for response files
    /// whose paths are inside reset scratch directories.
    #[allow(clippy::too_many_arguments)]
    pub fn run_uncached_admitted_with_setup<'a>(
        action: &'a Action,
        workspace_root: &'a Path,
        cache: &'a CacheProvider,
        stream_to_parent: bool,
        observer: Option<&'a dyn ActionOutputObserver>,
        lease: crate::ExecutionPermit,
        clean_paths: &'a [crate::WorkspacePath],
        create_dirs: &'a [crate::WorkspacePath],
        post_setup_inputs: &'a [crate::WorkspacePath],
        inline_files: &'a [(crate::WorkspacePath, Vec<u8>)],
        capture: crate::OutputCapture<'a>,
        remote_cacheable: bool,
    ) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
        Box::pin(async move {
            let executor = crate::resolve_executor(action)?;
            if !matches!(action, Action::RunCommand { .. }) {
                return Err(executor
                    .unsupported("command filesystem setup on a non-command action")
                    .into());
            }
            if lease.executor() != Some(executor) {
                return Err(executor
                    .unsupported("execution permit does not match the resolved executor")
                    .into());
            }
            let input_sandbox = matches!(
                action,
                Action::RunCommand {
                    sandbox: crate::SandboxMode::Inputs | crate::SandboxMode::CopiedInputs,
                    ..
                }
            ) && executor == Executor::Local;
            if !input_sandbox && !inline_files.is_empty() {
                return Err(executor
                    .unsupported("inline files outside native input sandboxes")
                    .into());
            }
            if !matches!(
                executor,
                Executor::Docker | Executor::Tuist | Executor::Reapi | Executor::TuistSandbox
            ) && !input_sandbox
                && !post_setup_inputs.is_empty()
            {
                return Err(executor
                    .unsupported("restoring inputs after command filesystem setup")
                    .into());
            }
            if matches!(
                action,
                Action::RunCommand {
                    sandbox: crate::SandboxMode::ReadOnlyWorkspace,
                    ..
                }
            ) && (!clean_paths.is_empty() || !create_dirs.is_empty())
            {
                return Err(executor
                    .unsupported("explicit filesystem setup in native input sandboxes")
                    .into());
            }
            execute::run_admitted_with_setup(
                action,
                workspace_root,
                cache,
                stream_to_parent,
                if remote_cacheable {
                    execute::RunMode::Normal
                } else {
                    execute::RunMode::Fresh
                },
                observer,
                Some(lease),
                crate::remote::CommandFilesystemSetup {
                    clean_paths,
                    create_dirs,
                    post_setup_inputs,
                    inline_files,
                },
                capture,
            )
            .await
        })
    }

    pub fn new(cas: Cas, workspace_root: impl Into<PathBuf>, opts: RunOpts) -> Self {
        Self::with_cache(CacheProvider::Local(cas), workspace_root, opts)
    }

    pub fn with_cache(
        cache: CacheProvider,
        workspace_root: impl Into<PathBuf>,
        opts: RunOpts,
    ) -> Self {
        Self {
            cache,
            workspace_root: workspace_root.into(),
            opts,
            resources: ExecutorResources::new(Arc::new(ResourcePool::new(DEFAULT_LIMITS.clone()))),
            transfer_slot: None,
            keyed_sources: Arc::new([]),
        }
    }

    /// Override host CPU slots, preserving explicit remote admission settings.
    /// A value of 0 is silently raised to 1.
    #[must_use]
    pub fn with_max_concurrency(mut self, n: usize) -> Self {
        let mut limits = self.resources.host().limits();
        limits.cpu_slots = n.max(1);
        self.resources = self
            .resources
            .with_host(Arc::new(ResourcePool::new(limits)));
        self
    }

    /// Replace the host budget, preserving explicit remote admission settings.
    #[must_use]
    pub fn with_resource_limits(mut self, limits: ResourceLimits) -> Self {
        self.resources = self
            .resources
            .with_host(Arc::new(ResourcePool::new(limits)));
        self
    }

    /// Supply shared domains, including a custom remote concurrency quota.
    /// Configure budgets before cloning runners or admitting work.
    #[must_use]
    pub fn with_executor_resources(mut self, resources: ExecutorResources) -> Self {
        self.resources = resources;
        self
    }

    /// Run fetches and downloads in a transfer slot the caller already holds,
    /// so a caller that takes other resources after the slot keeps that order.
    #[must_use]
    pub fn with_transfer_slot(mut self, slot: crate::TransferSlot) -> Self {
        self.transfer_slot = Some(Arc::new(slot));
        self
    }

    /// Name the source files in the keys of the actions to run, each with the
    /// digest the key was computed from. A result is stored only when they all
    /// kept those contents while the action ran.
    #[must_use]
    pub fn with_keyed_sources(mut self, sources: crate::KeyedSources) -> Self {
        self.keyed_sources = sources.into();
        self
    }

    async fn transfer_slot(&self) -> Arc<crate::TransferSlot> {
        match &self.transfer_slot {
            Some(slot) => Arc::clone(slot),
            None => Arc::new(crate::transfer_slot().await),
        }
    }

    pub(super) fn max_parallel_plan_tasks(&self) -> usize {
        self.resources
            .host()
            .max_parallel_actions()
            .saturating_add(self.resources.remote_concurrency())
    }

    pub fn cache(&self) -> &CacheProvider {
        &self.cache
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn run<'a>(
        &'a self,
        action: &'a Action,
    ) -> futures::future::BoxFuture<'a, Result<Outcome>> {
        Box::pin(async move {
            self.run_inner(action, false, execute::RunMode::Normal)
                .await
        })
    }

    pub fn run_streaming<'a>(
        &'a self,
        action: &'a Action,
    ) -> futures::future::BoxFuture<'a, Result<Outcome>> {
        Box::pin(async move { self.run_inner(action, true, execute::RunMode::Normal).await })
    }

    /// Execute without reading or writing the action cache, with shared admission.
    pub fn run_fresh<'a>(
        &'a self,
        action: &'a Action,
        stream_to_parent: bool,
    ) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
        Box::pin(async move {
            reject_uncached_observation(action)?;
            action.validate_execution_policy()?;
            let executor = crate::resolve_executor(action)?;
            let permit = self
                .resources
                .acquire(executor, action.resource_request())
                .await;
            Box::pin(execute::run_admitted(
                action,
                &self.workspace_root,
                &self.cache,
                stream_to_parent,
                execute::RunMode::Fresh,
                None,
                Some(permit.clone()),
            ))
            .await
        })
    }

    /// Bypass lookup and replace a successful action result under its placement key.
    pub async fn run_refresh(&self, action: &Action) -> Result<ActionResult> {
        reject_uncached_observation(action)?;
        self.run_inner(action, false, execute::RunMode::Fresh)
            .await
            .map(|outcome| outcome.result)
    }

    async fn run_inner(
        &self,
        action: &Action,
        stream_to_parent: bool,
        mode: execute::RunMode,
    ) -> Result<Outcome> {
        crate::remote::toolchain::run_placed(action, |placed| async move {
            self.run_placed(&placed, stream_to_parent, mode).await
        })
        .await
    }

    async fn run_placed(
        &self,
        action: &Action,
        stream_to_parent: bool,
        mode: execute::RunMode,
    ) -> Result<Outcome> {
        let executor = crate::resolve_executor(action)?;
        let key = action.digest();
        let _download_slot = if matches!(
            action,
            Action::Download { .. } | Action::DownloadFile { .. }
        ) {
            Some(self.transfer_slot().await)
        } else {
            None
        };
        let observation_lock = if let Action::FetchResponse { destination, .. } = action {
            action.validate_workspace_paths(&self.workspace_root)?;
            let slot = self.transfer_slot().await;
            Some(observation_lock::acquire(&self.workspace_root, destination, slot).await?)
        } else {
            None
        };
        if let Some(hit) = lookup_cached(
            action,
            &self.cache,
            &self.workspace_root,
            &key,
            Some(&self.resources),
            observation_lock.clone(),
            mode,
        )
        .await?
        {
            return Ok(hit);
        }
        action.validate_execution_policy()?;
        let permit = self
            .resources
            .acquire(executor, action.resource_request())
            .await;
        let permit = match &observation_lock {
            Some(lock) => permit.with_lifetime_owner(Arc::clone(lock)),
            None => permit,
        };
        if let Some(hit) = lookup_cached(
            action,
            &self.cache,
            &self.workspace_root,
            &key,
            None,
            observation_lock,
            mode,
        )
        .await?
        {
            return Ok(hit);
        }
        let check = self.check_sources(action, &permit).await;
        let result = Box::pin(execute::run_admitted(
            action,
            &self.workspace_root,
            &self.cache,
            stream_to_parent,
            mode,
            None,
            Some(permit.clone()),
        ))
        .await?;
        if matches!(action, Action::FetchResponse { .. }) {
            let winner =
                crate::establish_retained_observation(action, &self.cache, &result).await?;
            if winner != result {
                restore_observation(
                    action,
                    &winner,
                    &self.workspace_root,
                    &self.cache,
                    Some(permit),
                )
                .await?;
            }
            return Ok(Outcome {
                action: key,
                result: winner,
                cache: CacheState::Miss,
            });
        }
        if sources_changed(check, &permit).await {
            return Ok(Outcome {
                action: key,
                result,
                cache: CacheState::Miss,
            });
        }
        let opts = if mode == execute::RunMode::Fresh {
            RunOpts::default()
        } else {
            self.opts
        };
        store_result(action, &self.cache, opts, key, result).await
    }

    async fn check_sources(
        &self,
        action: &Action,
        permit: &crate::ExecutionPermit,
    ) -> Option<std::result::Result<crate::SourceCheck, tokio::task::JoinError>> {
        let Action::RunCommand { outputs, .. } = action else {
            return None;
        };
        if self.keyed_sources.is_empty() {
            return None;
        }
        let workspace = self.workspace_root.clone();
        let sources = Arc::clone(&self.keyed_sources);
        let written = outputs
            .iter()
            .map(|path| path.as_str().to_owned())
            .collect::<Vec<_>>();
        let check = permit
            .run_blocking(move || {
                crate::SourceCheck::begin(&workspace, sources.iter().cloned(), &written)
            })
            .await;
        Some(check)
    }
}

/// Whether a source changed since `check` began, so the result may not belong
/// to the action's key. A check that could not run proves nothing.
async fn sources_changed(
    check: Option<std::result::Result<crate::SourceCheck, tokio::task::JoinError>>,
    permit: &crate::ExecutionPermit,
) -> bool {
    let Some(check) = check else {
        return false;
    };
    let Ok(check) = check else {
        return true;
    };
    let Ok(changed) = permit
        .run_blocking(move || check.changed().map(str::to_owned))
        .await
    else {
        return true;
    };
    if let Some(path) = &changed {
        tracing::info!(%path, "source changed while the command ran; not caching its result");
    }
    changed.is_some()
}

/// Convenience: run a single action without constructing a [`Runner`].
/// This creates per-call budgets. Concurrent schedulers must reuse a [`Runner`]
/// or supply shared [`ExecutorResources`] for aggregate admission.
pub fn run<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cas: &'a Cas,
    opts: RunOpts,
) -> futures::future::BoxFuture<'a, Result<Outcome>> {
    Box::pin(async move {
        Box::pin(run_with_cache(
            action,
            workspace_root,
            &CacheProvider::Local(cas.clone()),
            opts,
        ))
        .await
    })
}

fn reject_uncached_observation(action: &Action) -> Result<()> {
    if matches!(action, Action::FetchResponse { .. }) {
        return Err(crate::Error::FetchResponse {
            reason: "retained observations cannot bypass authority; change refresh_identity and use Runner::run instead".into(),
        });
    }
    Ok(())
}

pub fn run_with_cache<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    opts: RunOpts,
) -> futures::future::BoxFuture<'a, Result<Outcome>> {
    Box::pin(async move {
        Runner::with_cache(cache.clone(), workspace_root, opts)
            .run(action)
            .await
    })
}

pub fn run_with_cache_streaming<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    opts: RunOpts,
) -> futures::future::BoxFuture<'a, Result<Outcome>> {
    Box::pin(async move {
        Runner::with_cache(cache.clone(), workspace_root, opts)
            .run_streaming(action)
            .await
    })
}

/// Execute graph work with caller-owned admission and optional output observation.
/// Blocking filesystem work and cleanup retain clones of the supplied lease.
/// Remote commands currently reject live output observers.
pub fn run_uncached_admitted<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    stream_to_parent: bool,
    observer: Option<&'a dyn ActionOutputObserver>,
    lease: crate::ExecutionPermit,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        reject_uncached_observation(action)?;
        let executor = crate::resolve_executor(action)?;
        if matches!(action, Action::RunCommand { .. }) && lease.executor() != Some(executor) {
            return Err(executor
                .unsupported("execution permit does not match the resolved executor")
                .into());
        }
        execute::run_admitted(
            action,
            workspace_root,
            cache,
            stream_to_parent,
            execute::RunMode::Normal,
            observer,
            Some(lease),
        )
        .await
    })
}

/// Execute a caller-admitted local command without reading or writing the
/// action cache and without storing its outputs. Sandboxed outputs are copied
/// back to the workspace, and the result lists none, so the caller records them
/// itself. Other executors fail closed.
pub fn run_uncached_admitted_leaving_outputs<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    observer: Option<&'a dyn ActionOutputObserver>,
    lease: Option<crate::ExecutionPermit>,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        reject_uncached_observation(action)?;
        let executor = crate::resolve_executor(action)?;
        if lease
            .as_ref()
            .is_some_and(|lease| lease.executor() != Some(executor))
        {
            return Err(executor
                .unsupported("execution permit does not match the resolved executor")
                .into());
        }
        execute::run_admitted_with_setup(
            action,
            workspace_root,
            cache,
            false,
            execute::RunMode::Fresh,
            observer,
            lease,
            crate::remote::CommandFilesystemSetup::default(),
            execute::OutputCapture::Leave,
        )
        .await
    })
}

/// Execute one action without reading or writing the action cache.
/// This is a caller-admitted primitive for local graph work. Use
/// [`Runner::run_fresh`] for hosted work so admission follows sandbox cleanup.
pub fn run_uncached<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    stream_to_parent: bool,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        reject_uncached_observation(action)?;
        Box::pin(execute::run(
            action,
            workspace_root,
            cache,
            stream_to_parent,
            false,
        ))
        .await
    })
}

/// Execute one action without the action cache and receive its output as it is
/// produced. The observer is best suited to interfaces that report a running
/// action, while the result continues to retain the complete streams in the
/// configured cache.
pub fn run_uncached_observed<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    stream_to_parent: bool,
    observer: &'a dyn ActionOutputObserver,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        reject_uncached_observation(action)?;
        Box::pin(execute::run_observed(
            action,
            workspace_root,
            cache,
            stream_to_parent,
            false,
            Some(observer),
        ))
        .await
    })
}

pub fn run_uncached_contract<'a>(
    action: &'a Action,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    stream_to_parent: bool,
) -> futures::future::BoxFuture<'a, Result<ActionResult>> {
    Box::pin(async move {
        reject_uncached_observation(action)?;
        Box::pin(execute::run(
            action,
            workspace_root,
            cache,
            stream_to_parent,
            true,
        ))
        .await
    })
}

/// Restore outputs with caller-owned memory admission retained by physical work.
pub fn materialize_outputs_admitted<'a>(
    result: &'a ActionResult,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
    lease: crate::ExecutionPermit,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(
        async move { outputs::restore_admitted(result, workspace_root, cache, Some(lease)).await },
    )
}

pub fn materialize_outputs<'a>(
    result: &'a ActionResult,
    workspace_root: &'a Path,
    cache: &'a CacheProvider,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move { outputs::restore(result, workspace_root, cache).await })
}

#[instrument(skip(action, cache, resources, observation_lock, mode), fields(action_digest = %key))]
async fn lookup_cached(
    action: &Action,
    cache: &CacheProvider,
    workspace_root: &Path,
    key: &Digest,
    resources: Option<&ExecutorResources>,
    observation_lock: Option<Arc<observation_lock::ObservationLock>>,
    mode: execute::RunMode,
) -> Result<Option<Outcome>> {
    if mode == execute::RunMode::Fresh || !action_uses_cache(action) {
        return Ok(None);
    }
    action.validate_workspace_paths(workspace_root)?;
    if matches!(action, Action::FetchResponse { .. }) {
        let Some(result) = crate::lookup_retained_observation(action, cache).await? else {
            return Ok(None);
        };
        let permit = match resources {
            Some(resources) => Some(resources.acquire_materialization().await),
            None => None,
        };
        let permit = permit.map(|permit| match observation_lock {
            Some(lock) => permit.with_lifetime_owner(lock),
            None => permit,
        });
        restore_observation(action, &result, workspace_root, cache, permit).await?;
        return Ok(Some(Outcome {
            action: *key,
            result,
            cache: CacheState::Hit,
        }));
    }
    match lookup_cached_available(action, cache, workspace_root, key, resources).await {
        Err(crate::Error::Cas(error)) if error.is_unavailable() => {
            warn!(action_digest = %key, error = %error, "cache unavailable; executing the action instead of reusing it");
            Ok(None)
        }
        result => result,
    }
}

async fn restore_observation(
    action: &Action,
    result: &ActionResult,
    workspace_root: &Path,
    cache: &CacheProvider,
    permit: Option<crate::ExecutionPermit>,
) -> Result<()> {
    outputs::restore_admitted(result, workspace_root, cache, permit)
        .await
        .map_err(|error| {
            if is_incomplete_cache_entry(&error) {
                crate::observation::missing_content(action)
            } else {
                error
            }
        })
}

async fn lookup_cached_available(
    action: &Action,
    cache: &CacheProvider,
    workspace_root: &Path,
    key: &Digest,
    resources: Option<&ExecutorResources>,
) -> Result<Option<Outcome>> {
    if let Some(hit) = cache.lookup_action_result(key).await? {
        let result = hit.result;
        // A partially-evicted or partially-synced entry can have its
        // action result present while a blob it points at is gone. The
        // captured stdout/stderr blobs are not restored to the workspace
        // here, but downstream consumers read them straight from the CAS,
        // so a "hit" that references a missing stream blob would crash
        // them. Verify those blobs exist before reporting a hit, and if
        // either is gone treat the entry as absent and re-execute.
        if !hit.blobs_available && !stream_blobs_present(&result, cache).await? {
            warn!("cached action is missing a captured stdout/stderr blob; re-executing");
            return Ok(None);
        }
        let permit = match resources {
            Some(resources) if !result.outputs.is_empty() => {
                Some(resources.acquire_materialization().await)
            }
            _ => None,
        };
        if let Action::ExtractZip {
            source,
            destination,
            ..
        } = action
        {
            execute::validate_local_zip_paths(workspace_root, source, destination)?;
            source
                .resolve(workspace_root)
                .symlink_metadata()
                .map_err(|error| crate::Error::FileAction {
                    action: "extract_zip",
                    path: source.as_str().to_string(),
                    source: error,
                })?;
        }
        match outputs::restore_admitted(&result, workspace_root, cache, permit).await {
            Ok(()) => {
                debug!("cache hit");
                return Ok(Some(Outcome {
                    action: *key,
                    result,
                    cache: CacheState::Hit,
                }));
            }
            // An action result survived but an output blob it references
            // is gone (evicted by `struo cache gc`, or never synced from a
            // remote tier). Treat the entry as absent and let the caller
            // re-execute rather than failing the build. `restore` stages
            // every output blob before materializing any of them, so a
            // missing blob leaves no partial output on disk.
            Err(err) if is_incomplete_cache_entry(&err) => {
                warn!(error = %err, "cached action outputs are unrestorable; re-executing");
                return Ok(None);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(None)
}

/// True when every captured stdout/stderr blob an action result
/// references is still present in the cache. A `false` here means the
/// entry is incomplete and the action should be re-executed rather than
/// returned as a hit a consumer cannot fully read.
async fn stream_blobs_present(result: &ActionResult, cache: &CacheProvider) -> Result<bool> {
    for digest in [result.stdout, result.stderr].into_iter().flatten() {
        if !cache.has_blob(&digest).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// True when a restore failed only because the cache is missing a blob
/// the action result points at - a recoverable "the cache lost data"
/// condition, distinct from a real I/O or corruption error the caller
/// should see.
fn is_incomplete_cache_entry(err: &crate::Error) -> bool {
    matches!(err, crate::Error::Cas(struo_cas::Error::BlobNotFound(_)))
}

#[instrument(skip(action, cache), fields(action_digest = %key))]
async fn store_result(
    action: &Action,
    cache: &CacheProvider,
    opts: RunOpts,
    key: Digest,
    result: ActionResult,
) -> Result<Outcome> {
    let uses_cache = action_uses_cache(action);
    let cacheable = uses_cache && (result.exit_code == 0 || opts.cache_failures);
    if cacheable {
        cache.put_action_result(&key, &result).await?;
    } else if !uses_cache {
        debug!("skipping action cache for non-cacheable action");
    } else {
        debug!(
            exit_code = result.exit_code,
            "skipping cache write for failure"
        );
    }
    Ok(Outcome {
        action: key,
        result,
        cache: CacheState::Miss,
    })
}

fn action_uses_cache(action: &Action) -> bool {
    !matches!(
        action,
        Action::LinkPath { .. }
            | Action::RunCommand {
                sandbox: crate::SandboxMode::ReadOnlyWorkspace,
                ..
            }
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod observation_tests;
