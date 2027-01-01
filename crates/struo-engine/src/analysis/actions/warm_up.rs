//! Runs the stateful form of commands that so far only built without state, at
//! a time nobody waits for them, and keeps nothing but the state.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use struo_cas::CacheProvider;
use struo_core::{
    CpuDemand, LocalExecutionState, ResourceLimits, ResourcePool, SandboxMode, WarmUp,
};
use struo_frontend::analysis::DeclaredAction;

use super::{local_reuse, lowering};
use crate::analysis::source_digest_cache::SourceDigestCache;

/// A warm-up is a bet that the checkout gets edited. This bounds the stake on
/// a machine that only ever builds once. One large crate can take over a
/// minute, and a command cut short leaves nothing usable behind.
const TIME_LIMIT: Duration = Duration::from_mins(10);
/// The build that started this process still has to exit.
const BUILD_EXIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Commands that follow a build at once, such as its tests, should not find a
/// warm-up that only just started.
const QUIET_PERIOD: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(20);
const CHECK_RESOURCES_EVERY: u32 = 10;
const SAMPLE_DEMAND_EVERY: Duration = Duration::from_millis(100);
/// Demand below this is what an idle desktop has.
const BUSY_PROCESSORS: f64 = 0.5;

/// Where tests put the processors other programs want. They share the machine
/// with others, so what those need must not decide what a test sees.
const TEST_DEMAND: &str = "STRUO_TEST_WARM_UP_DEMAND";

/// Leave a request to fill the state of `declared`, whose arguments already
/// include the ones that use it.
pub(super) fn request(workspace: &Path, declared: &DeclaredAction) {
    let Some(state) = declared.local_state.as_ref() else {
        return;
    };
    // Whatever the command writes besides its outputs would reach the
    // workspace, and a secret must not outlive the build that asked for it.
    if state.output_dir.is_none()
        || !declared.secrets.is_empty()
        || declared.inherit_parent_env
        || !declared.clean_paths.is_empty()
        || declared.stdout.is_some()
        || declared.stderr.is_some()
        || missing_input(workspace, declared).is_some()
    {
        return;
    }
    let written = serde_json::to_vec(declared)
        .map_err(anyhow::Error::from)
        .and_then(|request| struo_core::request_warm_up(workspace, &state.path, &request));
    if let Err(error) = written {
        tracing::debug!(error = %format!("{error:#}"), "could not request a state warm-up");
    }
}

/// A cached build can leave what a command reads in the cache. Nothing is
/// fetched for a warm-up.
fn missing_input<'a>(workspace: &Path, declared: &'a DeclaredAction) -> Option<&'a str> {
    declared
        .inputs
        .iter()
        .map(String::as_str)
        .chain(declared.arg_files.iter().map(|file| file.path.as_str()))
        .find(|path| !workspace.join(path).exists())
}

/// Why a warm-up ended before its last request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Interrupted,
    TimeLimit,
    Memory,
    Disk,
}

/// Whether other programs left the processors alone for a while.
///
/// Low priority is not enough to stay out of their way. A virtual machine or a
/// container often has more processors than its host gives it time for, and
/// low-priority work uses up that time like any other.
struct Quiet {
    demand: CpuDemand,
    sampled: Instant,
    since: Instant,
}

impl Quiet {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            demand: CpuDemand::new(),
            sampled: now,
            since: now,
        }
    }

    fn wanted(&mut self) -> Option<f64> {
        match std::env::var_os(TEST_DEMAND) {
            Some(path) => std::fs::read_to_string(path).ok()?.trim().parse().ok(),
            None => self.demand.sample(),
        }
    }

    fn lasted(&mut self) -> Duration {
        let now = Instant::now();
        if now.duration_since(self.sampled) >= SAMPLE_DEMAND_EVERY {
            self.sampled = now;
            if self
                .wanted()
                .is_some_and(|wanted| wanted >= BUSY_PROCESSORS)
            {
                self.since = now;
            }
        }
        now.duration_since(self.since)
    }

    /// Wait until nothing else needed the processors for [`QUIET_PERIOD`].
    async fn wait(&mut self, limits: &Limits<'_>) -> Option<Stop> {
        loop {
            let stop = limits.check_time();
            if stop.is_some() || self.lasted() >= QUIET_PERIOD {
                return stop;
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

struct Limits<'a> {
    session: &'a WarmUp,
    deadline: Instant,
}

impl Limits<'_> {
    fn check_time(&self) -> Option<Stop> {
        if self.session.interrupted() {
            Some(Stop::Interrupted)
        } else if Instant::now() >= self.deadline {
            Some(Stop::TimeLimit)
        } else {
            None
        }
    }

    async fn reached(&self) -> Stop {
        loop {
            if let Some(stop) = self.check_time() {
                return stop;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Whether taking `more` bytes would leave less than a sixteenth of the
    /// memory this process can see to everything else.
    fn check_memory(more: u64) -> Option<Stop> {
        if std::env::var_os(TEST_DEMAND).is_some() {
            return None;
        }
        struo_core::memory_headroom()
            .is_none_or(|(visible, free)| free < (visible / 16).saturating_add(more))
            .then_some(Stop::Memory)
    }
}

/// Fill the state earlier builds asked for. Ends early when a build starts,
/// the checkout disappears, or memory, disk or time run short.
pub fn run<'a>(
    workspace: &'a Path,
    cache: &'a CacheProvider,
    resource_limits: ResourceLimits,
) -> futures::future::BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        let config = struo_frontend::load_local_execution_state(workspace)?
            // State that was turned on makes builds wait for each other, so a
            // warm-up would hold them up.
            .filter(|config| config.automatic);
        let Some(config) = config.filter(|_| !struo_events_client::environment::is_ci()) else {
            return Ok(());
        };
        let workspace = &workspace.canonicalize()?;
        let Some(session) = WarmUp::start(workspace)? else {
            return Ok(());
        };
        let started = Instant::now();
        while session.build_running()? {
            if started.elapsed() > BUILD_EXIT_TIMEOUT {
                return Ok(());
            }
            tokio::time::sleep(POLL).await;
        }
        let mut limits = Limits {
            session: &session,
            deadline: started + TIME_LIMIT,
        };
        // The system may kill this process, and then nothing else stops the
        // command it runs.
        #[cfg(target_os = "linux")]
        struo_core::kill_actions_with_process();
        let resources =
            struo_core::ExecutorResources::new(Arc::new(ResourcePool::new(resource_limits)));
        // Opening the state deletes the outputs that new ones replaced. The next
        // build would have to do it otherwise, so it comes first.
        if let Err(error) = LocalExecutionState::open_if_idle(workspace, config.max_size) {
            tracing::debug!(error = %format!("{error:#}"), "replaced outputs stay for now");
        }
        // The build would have done this itself, so it doesn't wait for quiet.
        store_outputs(workspace, cache, &session, &resources, &limits).await?;
        let mut quiet = Quiet::new();
        if quiet.wait(&limits).await == Some(Stop::Interrupted) {
            return Ok(());
        }
        settle_outputs(workspace, &resources, &limits).await?;
        if session.requests()?.is_empty() {
            return Ok(());
        }
        // One compiler can take gigabytes, so checkouts take turns. One that
        // never gets its turn keeps its requests for the next time.
        let _turn = loop {
            if let Some(turn) = session.take_turn(cache.root())? {
                break turn;
            }
            if limits.check_time().is_some() {
                return Ok(());
            }
            tokio::time::sleep(POLL).await;
        };
        limits.deadline = Instant::now() + TIME_LIMIT;
        let Some(manager) = LocalExecutionState::open_if_idle(workspace, config.max_size)? else {
            return Ok(());
        };
        let mut filled = 0;
        let mut stopped = None;
        for path in session.requests()? {
            stopped = quiet.wait(&limits).await;
            if stopped.is_some() {
                break;
            }
            match fill(
                workspace, cache, &manager, &resources, &limits, &mut quiet, &path,
            )
            .await
            {
                Ok(Some(stop)) => {
                    stopped = Some(stop);
                    break;
                }
                Ok(None) => filled += 1,
                Err(error) => {
                    tracing::debug!(error = %format!("{error:#}"), "skipped a state warm-up");
                }
            }
            let _ = tokio::fs::remove_file(&path).await;
        }
        // What did not fit in the time limit is not worth a second one.
        if stopped == Some(Stop::TimeLimit) {
            for path in session.requests()? {
                let _ = tokio::fs::remove_file(&path).await;
            }
        }
        tracing::info!(
            filled,
            ?stopped,
            elapsed_ms = started.elapsed().as_millis(),
            "state warm-up finished"
        );
        // Interrupting waits for the session, so the state goes first.
        drop(manager);
        drop(session);
        Ok(())
    })
}

/// Store the outputs builds only hashed.
async fn store_outputs(
    workspace: &Path,
    cache: &CacheProvider,
    session: &WarmUp,
    resources: &struo_core::ExecutorResources,
    limits: &Limits<'_>,
) -> Result<()> {
    for (request, store) in session.stores()? {
        if store.is_current(workspace) {
            let output = struo_core::WorkspacePath::try_from(store.output.as_str())?;
            let lease = resources
                .acquire(
                    struo_core::Executor::Local,
                    &struo_core::ResourceRequest::default(),
                )
                .await;
            let stored = tokio::select! {
                stored = struo_core::capture_output_file_uncompressed(
                    &output, workspace, cache, &lease,
                ) => stored,
                _ = limits.reached() => return Ok(()),
            };
            // The build that stopped this may have left a newer request here.
            if limits.check_time().is_some() {
                return Ok(());
            }
            match stored {
                Ok(_) => tracing::debug!(output = %store.output, "stored a build's output"),
                Err(error) => {
                    tracing::debug!(output = %store.output, error = %format!("{error:#}"), "could not store a build's output");
                }
            }
        }
        let _ = tokio::fs::remove_file(&request).await;
    }
    Ok(())
}

/// Read the outputs the next build would otherwise read before it starts.
async fn settle_outputs(
    workspace: &Path,
    resources: &struo_core::ExecutorResources,
    limits: &Limits<'_>,
) -> Result<()> {
    let lease = resources
        .acquire(
            struo_core::Executor::Local,
            &struo_core::ResourceRequest::default(),
        )
        .await;
    let stopped = Arc::new(AtomicBool::new(false));
    let (workspace, stop) = (workspace.to_path_buf(), Arc::clone(&stopped));
    let marker = limits.session.marker();
    let settle = lease.run_blocking(move || {
        let started = Instant::now();
        SourceDigestCache::open(&workspace).settle_outputs(&workspace, || {
            stop.load(Ordering::Acquire) || !marker.exists()
        });
        tracing::debug!(
            duration_ms = started.elapsed().as_millis(),
            "checked the outputs of the last build"
        );
    });
    tokio::select! {
        biased;
        // A build waits for this process, and a large output takes a while to
        // read. The thread saves nothing once it is told to stop.
        _ = limits.reached() => stopped.store(true, Ordering::Release),
        settled = settle => settled?,
    }
    Ok(())
}

/// A directory with room for `outputs`, laid out as they are in `output_dir`.
async fn scratch_for(session: &WarmUp, outputs: &[String], output_dir: &str) -> Result<PathBuf> {
    let scratch = session.scratch()?;
    for output in outputs {
        let inside = Path::new(output).strip_prefix(output_dir)?;
        if let Some(parent) = inside.parent() {
            tokio::fs::create_dir_all(scratch.join(parent)).await?;
        }
    }
    Ok(scratch)
}

async fn fill(
    workspace: &Path,
    cache: &CacheProvider,
    manager: &LocalExecutionState,
    resources: &struo_core::ExecutorResources,
    limits: &Limits<'_>,
    quiet: &mut Quiet,
    request: &Path,
) -> Result<Option<Stop>> {
    let declared: DeclaredAction = serde_json::from_slice(&tokio::fs::read(request).await?)?;
    let state = declared.local_state.as_ref().context("no local state")?;
    let output_dir = state.output_dir.as_deref().context("no output directory")?;
    if manager.has_state(&state.path) {
        return Ok(None);
    }
    if !manager.has_room(state.estimated_growth_bytes) {
        return Ok(Some(Stop::Disk));
    }
    if let Some(missing) = missing_input(workspace, &declared) {
        anyhow::bail!("input {missing} is not in the workspace");
    }
    let mut action = lowering::lower_command(&declared, None, SandboxMode::Off)?;
    if lowering::needs_host_pin(&action) {
        action = tokio::task::spawn_blocking(move || {
            lowering::pin_toolchain_roots_to_host(&mut action);
            action
        })
        .await?;
    }
    anyhow::ensure!(
        matches!(
            &action,
            struo_core::Action::RunCommand {
                sandbox: SandboxMode::Off,
                ..
            }
        ) && struo_core::resolve_executor(&action)? == struo_core::Executor::Local,
        "only plain local commands keep state"
    );
    let lease = resources
        .acquire(struo_core::Executor::Local, action.resource_request())
        .await;
    if let Some(stop) = Limits::check_memory(lease.host_request().memory_bytes) {
        return Ok(Some(stop));
    }
    let scratch = scratch_for(limits.session, &declared.outputs, output_dir).await?;
    // A process that left its group can hold the state open for as long as it
    // likes, so waiting for the state has the same limits as the command.
    let transaction = tokio::select! {
        transaction = local_reuse::begin_managed(workspace, manager, state) => transaction?,
        stop = limits.reached() => return Ok(Some(stop)),
    };
    transaction.link_outputs(&scratch)?;
    // Requests run latest first. One that gets interrupted starts from nothing
    // again, so it must not hold up the others next time.
    std::fs::File::open(request)?.set_modified(std::time::UNIX_EPOCH)?;
    let lease = lease.with_local_state_lease(Some(&transaction));
    let stopped = {
        let mut execute = struo_core::run_uncached_admitted_leaving_outputs(
            &action,
            workspace,
            cache,
            None,
            Some(lease),
        );
        let mut polls = 0;
        let mut paused = false;
        let mut interval = tokio::time::interval(POLL);
        loop {
            tokio::select! {
                result = &mut execute => {
                    let exit_code = result?.exit_code;
                    anyhow::ensure!(exit_code == 0, "the command exited with {exit_code}");
                    break None;
                }
                _ = interval.tick() => {
                    let mut stop = limits.check_time();
                    if stop.is_none() && polls % CHECK_RESOURCES_EVERY == 0 {
                        stop = Limits::check_memory(0).or_else(|| {
                            transaction.check_capacity().is_err().then_some(Stop::Disk)
                        });
                    }
                    polls += 1;
                    if stop.is_some() {
                        break stop;
                    }
                    let resume_after = if paused { QUIET_PERIOD } else { SAMPLE_DEMAND_EVERY };
                    let pause = quiet.lasted() < resume_after;
                    // Repeated while it lasts, for a command that had not
                    // started the first time.
                    #[cfg(unix)]
                    if pause || paused {
                        struo_core::pause_action_process_groups(pause);
                    }
                    if pause != paused {
                        paused = pause;
                        tracing::debug!(paused, "other programs changed what they need");
                    }
                }
            }
        }
    };
    // It would run out again after every build.
    if matches!(stopped, Some(Stop::Memory | Stop::Disk)) {
        let _ = tokio::fs::remove_file(request).await;
    }
    // A build that started meanwhile may have replaced what the command read.
    if let Some(stop) = stopped.or_else(|| limits.check_time()) {
        return Ok(Some(stop));
    }
    tokio::select! {
        committed = transaction.commit() => committed.map(|()| None),
        stop = limits.reached() => Ok(Some(stop)),
    }
}
