//! Run one action on a remote execution provider from an embedding program.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    Action, CacheState, ExecutorResources, InputDigestBuilder, NetworkPolicy, OutputSymlinkMode,
    Platform, RemoteExecution, ResourceLimits, ResourcePool, ResourceRequest, RunOpts, Runner,
    SandboxMode, WorkspacePath,
};

use crate::infrastructure::Origin;
use crate::{Cache, Error, Result};

const INPUT_DIGEST_DOMAIN: &[u8] = b"struo.sdk.compute.inputs.v1\0";

/// Whether [`Compute::run`] reads and writes the action cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CachePolicy {
    /// Return a cached result when one exists and store a new successful one.
    #[default]
    ReadWrite,
    /// Always run, then store a successful result for later readers.
    WriteOnly,
    /// Always run and leave the cache unchanged, for commands that are not
    /// reproducible, such as tests against a live service.
    Off,
}

/// One command, its inputs by content digest, and the outputs it declares.
#[derive(Debug, Clone)]
pub struct RemoteAction {
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    cwd: Option<String>,
    inputs: BTreeMap<String, Digest>,
    outputs: Vec<String>,
    resources: ResourceRequest,
    timeout: Option<Duration>,
    platform: Option<Platform>,
    cache_policy: CachePolicy,
    accept_undeclared_size: bool,
}

impl RemoteAction {
    /// A command given as a program and its separate arguments.
    pub fn new<I, S>(argv: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            env: BTreeMap::new(),
            cwd: None,
            inputs: BTreeMap::new(),
            outputs: Vec::new(),
            resources: ResourceRequest::default(),
            timeout: None,
            platform: None,
            cache_policy: CachePolicy::default(),
            accept_undeclared_size: false,
        }
    }

    /// Set an environment variable. Nothing else from the caller's
    /// environment reaches the command.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }

    /// Run the command in this directory, relative to the action root.
    #[must_use]
    pub fn cwd(mut self, path: impl Into<String>) -> Self {
        self.cwd = Some(path.into());
        self
    }

    /// Place the file or directory stored under `digest` at `path`.
    #[must_use]
    pub fn input(mut self, path: impl Into<String>, digest: Digest) -> Self {
        self.inputs.insert(path.into(), digest);
        self
    }

    /// Declare a file or directory the command produces at `path`.
    #[must_use]
    pub fn output(mut self, path: impl Into<String>) -> Self {
        self.outputs.push(path.into());
        self
    }

    /// CPUs the command needs. Providers that cannot supply them are skipped.
    #[must_use]
    pub fn cpus(mut self, cpus: usize) -> Self {
        self.resources.cpu_slots = cpus.max(1);
        self
    }

    /// Memory the command needs. Providers that cannot supply it are skipped.
    #[must_use]
    pub fn memory_bytes(mut self, bytes: u64) -> Self {
        self.resources.memory_bytes = bytes;
        self
    }

    /// Stop the command after `timeout`.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Run only on providers that declare this platform, such as
    /// `Platform::new("linux", "aarch64")`. Without one, any provider fits.
    #[must_use]
    pub fn platform(mut self, platform: Platform) -> Self {
        self.platform = Some(platform);
        self
    }

    /// Also place the action on providers that do not declare their
    /// machine size, which may run it with fewer CPUs or less memory than
    /// requested. Without this, a request above one CPU or with a memory
    /// amount only goes to providers that declare enough.
    #[must_use]
    pub fn accept_undeclared_size(mut self) -> Self {
        self.accept_undeclared_size = true;
        self
    }

    /// Choose whether this action reads and writes the cache.
    #[must_use]
    pub fn cache_policy(mut self, policy: CachePolicy) -> Self {
        self.cache_policy = policy;
        self
    }
}

/// The outcome of [`Compute::run`].
#[derive(Debug, Clone)]
pub struct Run {
    /// Key the result is cached under.
    pub action_digest: Digest,
    /// Name of the infrastructure that ran the action or held its result.
    pub placement: String,
    /// Whether the result came from the cache without running the command.
    pub cached: bool,
    /// Exit code, captured streams, and declared outputs by digest.
    pub result: ActionResult,
}

/// Runs actions on remote execution providers, with results cached.
///
/// A `Compute` holds an ordered pool of providers. Each action goes to the
/// first provider whose declared limits fit its CPUs, memory, timeout and
/// platform. A provider that declares no machine size only takes actions
/// that ask for one CPU and no set memory, unless the action accepts that.
#[derive(Clone)]
pub struct Compute {
    pool: Vec<RemoteExecution>,
    state_root: PathBuf,
    resources: ExecutorResources,
}

impl Compute {
    /// Place actions on these providers, in order of preference.
    pub fn new(pool: impl IntoIterator<Item = RemoteExecution>) -> Self {
        Self {
            pool: pool.into_iter().collect(),
            state_root: struo_core::Xdg::from_env().struo_data().join("compute"),
            resources: shared_resources().clone(),
        }
    }

    /// Use the execution provider the command line would use for
    /// `workspace`, or the infrastructure named `provider` in it.
    pub fn from_workspace(workspace: impl AsRef<Path>, provider: Option<&str>) -> Result<Self> {
        Self::resolve(&Origin::default(), Some(workspace.as_ref()), provider)
    }

    /// Use the execution provider chosen where `cache` was opened, by its
    /// [`Infrastructure`](crate::Infrastructure) or its workspace, or the
    /// infrastructure named `provider` there.
    pub fn from_cache(cache: &Cache, provider: Option<&str>) -> Result<Self> {
        let origin = cache.origin();
        if !origin.configures() {
            return Err(Error::InvalidArgument(
                "nothing chooses an execution provider; open the cache with a workspace or an \
                 infrastructure that does, or pass a pool of providers"
                    .into(),
            ));
        }
        Self::resolve(origin, origin.workspace(), provider)
    }

    fn resolve(origin: &Origin, workspace: Option<&Path>, provider: Option<&str>) -> Result<Self> {
        let xdg = struo_core::Xdg::from_env();
        let binding = origin.within(workspace, |workspace| {
            configured_provider(workspace, &xdg, provider).map(|binding| {
                struo_frontend::bind_execution_environment(binding, |name| {
                    struo_cas::credentials::var(name).ok()
                })
            })
        })??;
        if binding.properties.contains_key("worker_pool") {
            return Err(Error::Configuration(
                format!(
                    "infrastructure `{}` sets worker_pool, which only the command line supports; \
                     remove it or pass a provider without one",
                    binding.provider
                )
                .into(),
            ));
        }
        Ok(Self::new([binding]))
    }

    /// Keep durable state, such as cleanup records for paid sandboxes,
    /// under `root` instead of the user's data directory.
    #[must_use]
    pub fn with_state_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.state_root = root.into();
        self
    }

    /// Admit actions that run on this machine against `bytes` of memory
    /// instead of the default, two thirds of the memory the host has. Every
    /// `Compute` without a limit of its own shares one default budget.
    #[must_use]
    pub fn with_memory_limit(mut self, bytes: u64) -> Self {
        self.resources = ExecutorResources::new(Arc::new(ResourcePool::new(
            ResourceLimits::default().with_memory_bytes(bytes),
        )));
        self
    }

    /// Run `action`, or return its cached result.
    ///
    /// Inputs are restored from `cache`, outputs are stored in it, and the
    /// result refers to them by digest. Each call has its own retry budget.
    pub async fn run(&self, cache: &Cache, action: RemoteAction) -> Result<Run> {
        prepare_host()?;
        // Erasing the type proves it is `Send` here, so an embedder can spawn
        // this future without raising its own crate's recursion limit.
        let run: Pin<Box<dyn Future<Output = Result<Run>> + Send + '_>> =
            Box::pin(self.run_scoped(cache.provider(), action));
        struo_core::with_operation_supervision(struo_core::with_state_root(
            self.state_root.clone(),
            run,
        ))
        .await
    }

    async fn run_scoped(&self, cache: &CacheProvider, request: RemoteAction) -> Result<Run> {
        let timeout_ms = request
            .timeout
            .map(|timeout| u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
        let mut rejections = Vec::new();
        let mut candidates = Vec::new();
        for remote in &self.pool {
            let limits = match struo_core::static_executor_limits(remote) {
                Ok(limits) => self.with_host_size(remote, limits),
                Err(error) => {
                    rejections.push((remote.provider.clone(), error.to_string()));
                    continue;
                }
            };
            if let Some(reason) = limits.rejection(
                &request.resources,
                timeout_ms,
                request.platform.as_ref(),
                request.accept_undeclared_size,
            ) {
                rejections.push((remote.provider.clone(), reason));
                continue;
            }
            match struo_core::bind_execution_image(remote.clone(), cache).await {
                Ok(remote) => {
                    let action = build_action(&request, remote.clone(), timeout_ms)?;
                    candidates.push((remote, action));
                }
                Err(error) => rejections.push((remote.provider.clone(), error.to_string())),
            }
        }

        if request.cache_policy == CachePolicy::ReadWrite {
            for (remote, action) in &candidates {
                let action_digest = action.digest();
                if let Some(result) = complete_cached_result(cache, &action_digest).await? {
                    return Ok(Run {
                        action_digest,
                        placement: remote.provider.clone(),
                        cached: true,
                        result,
                    });
                }
            }
        }

        for (remote, action) in candidates {
            let limits = match struo_core::executor_limits(&remote, cache).await {
                Ok(limits) => self.with_host_size(&remote, limits),
                Err(error) => {
                    rejections.push((remote.provider.clone(), error.to_string()));
                    continue;
                }
            };
            if let Some(reason) = limits.rejection(
                &request.resources,
                timeout_ms,
                request.platform.as_ref(),
                request.accept_undeclared_size,
            ) {
                rejections.push((remote.provider.clone(), reason));
                continue;
            }
            return self
                .execute(cache, &request, remote.provider.clone(), &action)
                .await;
        }
        Err(Error::Unplaceable { rejections })
    }

    /// Executors that run on this machine admit work through its resource pool,
    /// which clamps a larger request, so they fit nothing above the pool's size.
    fn with_host_size(
        &self,
        remote: &RemoteExecution,
        mut limits: struo_core::ExecutorLimits,
    ) -> struo_core::ExecutorLimits {
        let on_host = struo_core::Executor::from_binding(remote)
            .is_ok_and(|executor| executor.resource_domain() == struo_core::ResourceDomain::Host);
        if on_host {
            let host = self.resources.host().limits();
            limits.max_cpu_slots = Some(
                limits
                    .max_cpu_slots
                    .map_or(host.cpu_slots, |max| max.min(host.cpu_slots)),
            );
            if host.memory_bytes > 0 {
                limits.max_memory_bytes = Some(
                    limits
                        .max_memory_bytes
                        .map_or(host.memory_bytes, |max| max.min(host.memory_bytes)),
                );
            }
        }
        limits
    }

    async fn execute(
        &self,
        cache: &CacheProvider,
        request: &RemoteAction,
        placement: String,
        action: &Action,
    ) -> Result<Run> {
        let scratch_parent = self.state_root.join("scratch");
        std::fs::create_dir_all(&scratch_parent).map_err(|source| struo_cas::Error::Io {
            path: scratch_parent.clone(),
            source,
        })?;
        let stale = scratch_parent.clone();
        let _ = tokio::task::spawn_blocking(move || remove_stale_scratch(&stale)).await;
        let scratch =
            tempfile::tempdir_in(&scratch_parent).map_err(|source| struo_cas::Error::Io {
                path: scratch_parent.clone(),
                source,
            })?;
        let inputs = ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: request
                .inputs
                .iter()
                .map(|(path, digest)| (path.clone(), *digest))
                .collect(),
        };
        struo_core::materialize_outputs(&inputs, scratch.path(), cache).await?;

        let runner = Runner::with_cache(cache.clone(), scratch.path(), RunOpts::default())
            .with_executor_resources(self.resources.clone());
        let action_digest = action.digest();
        let (result, cached) = match request.cache_policy {
            CachePolicy::ReadWrite => {
                let outcome = runner.run(action).await?;
                (outcome.result, matches!(outcome.cache, CacheState::Hit))
            }
            CachePolicy::WriteOnly => {
                let result = runner.run_fresh(action, false).await?;
                if result.exit_code == 0 {
                    cache.put_action_result(&action_digest, &result).await?;
                }
                (result, false)
            }
            CachePolicy::Off => (runner.run_fresh(action, false).await?, false),
        };
        tokio::task::spawn_blocking(move || drop(scratch));
        Ok(Run {
            action_digest,
            placement,
            cached,
            result,
        })
    }
}

/// Scratch directories a crashed or cancelled run left behind. A day is far
/// longer than any run, so a directory that old is not in use.
fn remove_stale_scratch(parent: &Path) {
    const STALE: Duration = Duration::from_hours(24);
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// A cached result whose stdout, stderr and outputs are all still stored.
/// An entry with an evicted blob, or a cache that cannot be reached, is a
/// miss, so the action runs again instead of failing on restore.
async fn complete_cached_result(
    cache: &CacheProvider,
    action_digest: &Digest,
) -> Result<Option<ActionResult>> {
    let hit = match cache.lookup_action_result(action_digest).await {
        Ok(Some(hit)) => hit,
        Ok(None) => return Ok(None),
        Err(error) if error.is_unavailable() => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !hit.blobs_available {
        let empty = Digest::of_bytes(&[]);
        let result = &hit.result;
        for digest in result
            .stdout
            .iter()
            .chain(&result.stderr)
            .chain(result.outputs.values())
            .filter(|digest| **digest != empty)
        {
            if !cache.has_blob(digest).await? {
                return Ok(None);
            }
        }
    }
    Ok(Some(hit.result))
}

/// Set up what the engine needs from the program that hosts it, before it runs
/// any command.
pub(crate) fn prepare_host() -> Result<()> {
    struo_host_tree::program::embed();
    struo_sandboxes::install();
    struo_core::prepare_embedding().map_err(|error| Error::Execution(error.into()))
}

/// The provider `workspace` or the user's configuration chooses. The command
/// line falls back to a virtual machine it bundles, which an embedding program
/// does not have.
pub(crate) fn configured_provider(
    workspace: &Path,
    xdg: &struo_core::Xdg,
    provider: Option<&str>,
) -> Result<RemoteExecution> {
    struo_frontend::configured_execution_provider(
        workspace,
        &xdg.config_home.join("struo").join("config.toml"),
        provider,
    )?
    .ok_or_else(|| {
        Error::Configuration(
            format!(
                "{} does not choose an execution provider; name one in its struo.star, such as \
                 `use_infrastructure(execution = {{\"provider\": \"farm\"}})`, or pass a provider",
                if workspace.as_os_str().is_empty() {
                    "the cache's infrastructure".to_string()
                } else {
                    format!("`{}`", workspace.display())
                }
            )
            .into(),
        )
    })
}

/// One memory budget for every `Compute` in the process, so two handles do
/// not each admit work against the whole machine.
pub(crate) fn shared_resources() -> &'static ExecutorResources {
    static RESOURCES: OnceLock<ExecutorResources> = OnceLock::new();
    RESOURCES.get_or_init(|| {
        ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::default())))
    })
}

fn build_action(
    request: &RemoteAction,
    mut remote: RemoteExecution,
    timeout_ms: Option<u64>,
) -> Result<Action> {
    if let Some(platform) = &request.platform {
        remote
            .properties
            .insert("requested_platform".into(), platform.to_string().into());
    }
    let mut digest = InputDigestBuilder::new(INPUT_DIGEST_DOMAIN);
    for (path, content) in &request.inputs {
        digest.push_keyed(path.as_bytes(), content);
    }
    Ok(Action::RunCommand {
        argv: request.argv.clone(),
        env: request.env.clone(),
        cwd: request.cwd.as_deref().map(workspace_path).transpose()?,
        input_digest: Some(digest.finish()),
        inputs: request
            .inputs
            .keys()
            .map(|path| workspace_path(path))
            .collect::<Result<_>>()?,
        outputs: request
            .outputs
            .iter()
            .map(|path| workspace_path(path))
            .collect::<Result<_>>()?,
        stdout_path: None,
        stderr_path: None,
        output_symlink_mode: OutputSymlinkMode::default(),
        resources: request.resources.clone(),
        sandbox: SandboxMode::default(),
        network: NetworkPolicy::default(),
        timeout_ms,
        success_exit_codes: vec![0],
        remote: Some(Box::new(remote)),
        toolchain_guard: None,
    })
}

fn workspace_path(path: &str) -> Result<WorkspacePath> {
    WorkspacePath::try_from(path).map_err(|error| Error::InvalidPath {
        path: path.to_string(),
        message: error.to_string(),
    })
}

#[cfg(test)]
mod tests;
