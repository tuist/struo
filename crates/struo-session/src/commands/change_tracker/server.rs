use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use struo_cas::Digest;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::journal::{changes_since, push_record, Journal};
use super::protocol::{Request, Response};
use super::{ChangePosition, ChangeSnapshot};

/// How long a barrier waits for the watcher to report its own fence file.
///
/// A barrier writes a sentinel into a watched directory and waits to be
/// told about it. Because watch backends deliver events in order, seeing
/// the sentinel proves every earlier event has already landed in the
/// journal. That makes the wait bounded by the backend's coalescing
/// latency, which on macOS `FSEvents` reaches several seconds when the
/// machine is busy, so the budget is generous rather than tight: timing
/// out costs a caller its incremental fast path, and the default used to
/// be short enough to lose that path under load.
const DEFAULT_FENCE_TIMEOUT: Duration = Duration::from_secs(9);

/// How many fence sentinels one barrier will try before giving up. The
/// budget above is split evenly across them.
const FENCE_ATTEMPTS: u32 = 3;

/// Override for [`DEFAULT_FENCE_TIMEOUT`], in whole seconds. Lets a
/// heavily loaded or slow-filesystem host buy more headroom without a
/// rebuild.
const FENCE_TIMEOUT_ENV: &str = "STRUO_CHANGE_TRACKER_FENCE_TIMEOUT_SECS";

/// How long the daemon gives the platform's change notification service to
/// accept its watch registrations before deciding the service is unavailable.
const DEFAULT_WATCH_REGISTRATION_TIMEOUT: Duration = Duration::from_secs(10);

/// Override for [`DEFAULT_WATCH_REGISTRATION_TIMEOUT`], in whole seconds.
const WATCH_REGISTRATION_TIMEOUT_ENV: &str = "STRUO_CHANGE_TRACKER_WATCH_TIMEOUT_SECS";

/// Ends the process if it is not disarmed in time.
///
/// Used to bound work that blocks inside the platform's change notification
/// service, where no cooperative cancellation is available.
struct WatchdogTimer {
    disarmed: Arc<AtomicBool>,
}

impl WatchdogTimer {
    fn start(after: Duration) -> Self {
        let disarmed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&disarmed);
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if flag.load(Ordering::Relaxed) {
                return;
            }
            tracing::error!(
                ?after,
                "registering filesystem watches did not finish; the platform change \
                 notification service is not responding, so the tracker is exiting"
            );
            // A normal return would unwind into a runtime that waits for the
            // blocked thread, so leave immediately.
            std::process::exit(1);
        });
        Self { disarmed }
    }

    fn disarm(self) {
        self.disarmed.store(true, Ordering::Relaxed);
    }
}

pub(super) fn watch_registration_timeout() -> Duration {
    std::env::var(WATCH_REGISTRATION_TIMEOUT_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map_or(DEFAULT_WATCH_REGISTRATION_TIMEOUT, Duration::from_secs)
}

/// Effective fence wait, honouring [`FENCE_TIMEOUT_ENV`].
pub(super) fn fence_timeout() -> Duration {
    std::env::var(FENCE_TIMEOUT_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map_or(DEFAULT_FENCE_TIMEOUT, Duration::from_secs)
}

#[derive(Default)]
struct ChangeJournal {
    source: Journal,
    output: Journal,
}

struct TrackerState {
    workspace: PathBuf,
    instance_id: String,
    source_generation: AtomicU64,
    output_generation: AtomicU64,
    journal: Mutex<ChangeJournal>,
    fences: Mutex<BTreeMap<String, oneshot::Sender<()>>>,
    source_watcher: Mutex<Option<RecommendedWatcher>>,
    watched_outputs: Mutex<BTreeMap<PathBuf, OutputIdentity>>,
    root_fingerprint: Mutex<Digest>,
    /// Something a watch is bound to was deleted or renamed. The fingerprint
    /// cannot always tell: a filesystem gives the inode of a deleted file to
    /// the next one, and a copy keeps names, sizes and times.
    watch_lost: AtomicBool,
}

pub(super) async fn serve(workspace: &Path, socket: &Path) -> Result<()> {
    let workspace = std::fs::canonicalize(workspace).context("resolving tracked workspace")?;
    let Some(mut owner) = SocketOwner::acquire(socket)? else {
        tracing::debug!("filesystem change tracker already owns the socket");
        return Ok(());
    };
    let root_fingerprint = root_fingerprint(&workspace)?;
    let state = Arc::new(TrackerState {
        workspace,
        instance_id: Uuid::now_v7().to_string(),
        source_generation: AtomicU64::new(0),
        output_generation: AtomicU64::new(0),
        journal: Mutex::new(ChangeJournal::default()),
        fences: Mutex::new(BTreeMap::new()),
        source_watcher: Mutex::new(None),
        watched_outputs: Mutex::new(BTreeMap::new()),
        root_fingerprint: Mutex::new(root_fingerprint),
        watch_lost: AtomicBool::new(false),
    });
    let callback_state = Arc::clone(&state);
    let mut source_watcher = source_watcher(move |event| {
        callback_state.handle_event(event);
    })
    .context("creating filesystem change tracker")?;
    // Registering a watch is a blocking call into the platform's change
    // notification service, and that service can stop answering: on macOS a
    // wedged `fseventsd` leaves `FSEventStreamStart` waiting on a Mach reply
    // that never comes. A daemon parked there never reaches its socket, so
    // every later invocation finds the socket cold, waits, and gives up.
    //
    // A timeout around the call cannot rescue this. Dropping a blocking task
    // does not cancel it, and the runtime waits for blocking tasks on
    // shutdown, so the process would stay alive holding the same descriptors.
    // A watchdog thread that ends the process is the only thing that reliably
    // stops a thread blocked in a system call, and ending it is the right
    // outcome: a tracker that cannot watch has nothing to offer, and the
    // client already treats a tracker that never appears as "fall back to full
    // validation".
    let watchdog = WatchdogTimer::start(watch_registration_timeout());
    watch_sources(&mut source_watcher, &state.workspace)?;
    watchdog.disarm();
    *state
        .source_watcher
        .lock()
        .expect("change tracker watcher lock poisoned") = Some(source_watcher);
    let listener = owner.bind().await?;
    let mut workspace_check = tokio::time::interval(Duration::from_millis(100));
    workspace_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    workspace_check.tick().await;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted.context("accepting tracker client")?;
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    if let Err(error) = handle_client(stream, state).await {
                        tracing::debug!(%error, "filesystem change tracker client failed");
                    }
                });
            }
            _ = workspace_check.tick() => {
                if !state.workspace.exists() {
                    break;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
type StaleUnlinkGate = (oneshot::Sender<()>, oneshot::Receiver<()>);

#[cfg(test)]
tokio::task_local! {
    static BEFORE_STALE_UNLINK: Mutex<Option<StaleUnlinkGate>>;
}

struct SocketOwner<'a> {
    socket: &'a Path,
    _lock: File,
    bound: bool,
}

impl<'a> SocketOwner<'a> {
    fn acquire(socket: &'a Path) -> Result<Option<Self>> {
        if let Some(parent) = socket.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("creating change tracker directory {}", parent.display())
            })?;
        }
        let path = socket.with_extension("lock");
        // Keep the lock inode across restarts so contenders cannot lock different files.
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .with_context(|| format!("opening change tracker lock {}", path.display()))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self {
                socket,
                _lock: lock,
                bound: false,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error)
                .with_context(|| format!("locking change tracker socket {}", socket.display())),
        }
    }

    async fn bind(&mut self) -> Result<UnixListener> {
        let socket = self.socket;
        // Only lock-aware daemons use this address. A socket left by a prior
        // owner is stale once we hold the lock, even if a connect would race.
        match tokio::fs::symlink_metadata(socket).await {
            Ok(metadata) if metadata.file_type().is_socket() => {
                #[cfg(test)]
                if let Ok(Some((ready, resume))) =
                    BEFORE_STALE_UNLINK.try_with(|gate| gate.lock().unwrap().take())
                {
                    ready.send(()).unwrap();
                    resume.await.unwrap();
                }
                std::fs::remove_file(socket).with_context(|| {
                    format!("removing stale tracker socket {}", socket.display())
                })?;
            }
            Ok(_) => anyhow::bail!("change tracker path is not a socket: {}", socket.display()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("inspecting change tracker socket {}", socket.display())
                })
            }
        }
        let listener = super::socket::bind(socket)
            .with_context(|| format!("binding change tracker socket {}", socket.display()))?;
        self.bound = true;
        Ok(listener)
    }
}

impl Drop for SocketOwner<'_> {
    fn drop(&mut self) {
        if self.bound {
            let _ = std::fs::remove_file(self.socket);
        }
    }
}

async fn handle_client(stream: UnixStream, state: Arc<TrackerState>) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    BufReader::new(read).read_line(&mut line).await?;
    let response = match serde_json::from_str::<Request>(&line) {
        Ok(request) if request.command == "barrier" => {
            match state
                .barrier(&request.outputs, request.since.as_ref())
                .await
            {
                Ok(snapshot) => Response::success(snapshot),
                Err(error) => Response::error(error.to_string()),
            }
        }
        // A position with no barrier. The caller is asking where the journal
        // stands right now, accepting that writes it made moments ago may not
        // be in it yet, because it already knows what it wrote and can account
        // for those itself.
        Ok(request) if request.command == "position" => match state.register(&request.outputs) {
            Ok(()) => Response::success(state.snapshot_since(request.since.as_ref())),
            Err(error) => Response::error(error.to_string()),
        },
        Ok(request) => Response::error(format!("unknown tracker command `{}`", request.command)),
        Err(error) => Response::error(format!("invalid tracker request: {error}")),
    };
    write.write_all(&serde_json::to_vec(&response)?).await?;
    write.write_all(b"\n").await?;
    write.shutdown().await?;
    Ok(())
}

impl TrackerState {
    /// Bring the watch set up to date without waiting for anything.
    fn register(self: &Arc<Self>, outputs: &[String]) -> Result<()> {
        self.ensure_fence_watch()?;
        self.refresh_source_watcher()?;
        self.track_outputs(outputs)
    }

    async fn barrier(
        self: &Arc<Self>,
        outputs: &[String],
        since: Option<&ChangePosition>,
    ) -> Result<ChangeSnapshot> {
        self.register(outputs)?;
        let budget = fence_timeout();
        let per_attempt = budget / FENCE_ATTEMPTS;
        // Retry rather than fail on the first miss. The three calls above
        // can each rebuild the watcher, and a freshly started watch stream
        // does not report a write issued in the same instant, so the first
        // fence after a rebuild can be dropped through no fault of the
        // caller. A live stream answers in milliseconds, so a retry costs
        // nothing on the normal path and is the only thing that rescues the
        // rebuild window.
        for attempt in 1..=FENCE_ATTEMPTS {
            let observed = self.wait_for_fence(per_attempt).await?;
            // The events before the fence can say that a watch was lost, and
            // whatever happened in its place since then went unseen.
            if self.watch_lost.load(Ordering::Acquire) {
                self.register(outputs)?;
            }
            if observed {
                return Ok(self.snapshot_since(since));
            }
            tracing::debug!(
                attempt,
                attempts = FENCE_ATTEMPTS,
                ?per_attempt,
                "filesystem event barrier missed its fence, retrying"
            );
        }
        anyhow::bail!(
            "timed out after {budget:?} waiting for the filesystem event barrier; \
             set {FENCE_TIMEOUT_ENV} to raise the budget"
        )
    }

    /// Write one fence sentinel and wait up to `timeout` to be told about
    /// it. `Ok(false)` means the wait elapsed, which is retryable.
    async fn wait_for_fence(self: &Arc<Self>, timeout: Duration) -> Result<bool> {
        let token = Uuid::now_v7().to_string();
        let path = self
            .workspace
            .join(".struo")
            .join("watch-fences")
            .join(&token);
        let (send, receive) = oneshot::channel();
        self.fences
            .lock()
            .expect("change tracker fence lock poisoned")
            .insert(token.clone(), send);
        if let Err(error) = tokio::fs::write(&path, []).await {
            self.remove_fence(&token);
            return Err(error.into());
        }
        let observed = tokio::time::timeout(timeout, receive).await;
        let _ = tokio::fs::remove_file(path).await;
        if observed.is_err() {
            self.remove_fence(&token);
            return Ok(false);
        }
        Ok(true)
    }

    fn handle_event(&self, event: notify::Result<Event>) {
        let Ok(event) = event else {
            self.record_source_changes(None);
            self.record_output_changes(None);
            return;
        };
        let unknown_changes = event.need_rescan() || event.paths.is_empty();
        if unknown_changes {
            self.record_source_changes(None);
            self.record_output_changes(None);
        }
        let nonmutating_access = matches!(
            event.kind,
            EventKind::Access(
                AccessKind::Read
                    | AccessKind::Open(_)
                    | AccessKind::Close(AccessMode::Read | AccessMode::Execute)
            )
        );
        let detached = matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        );
        let mut source_changes = BTreeSet::new();
        let mut output_changes = BTreeSet::new();
        let mut fence_tokens = Vec::new();
        for path in event.paths {
            let relative = path.strip_prefix(&self.workspace).unwrap_or(&path);
            // `watch_sources` watches each entry of the root by itself.
            if detached && relative.components().count() == 1 {
                self.watch_lost.store(true, Ordering::Release);
            }
            match fence_class(relative) {
                FenceClass::File(token) => {
                    fence_tokens.push(token);
                    continue;
                }
                FenceClass::Directory => continue,
                FenceClass::NotFence => {}
            }
            if unknown_changes || nonmutating_access {
                continue;
            }
            match tracked_area(relative) {
                TrackedArea::Source => {
                    tracing::trace!(
                        path = %relative.display(),
                        kind = ?event.kind,
                        "filesystem change tracker observed source change"
                    );
                    source_changes.insert(relative.to_string_lossy().into_owned());
                }
                TrackedArea::Output => {
                    output_changes.insert(relative.to_string_lossy().into_owned());
                }
                TrackedArea::Ignored => {}
            }
        }
        if !source_changes.is_empty() {
            self.record_source_changes(Some(source_changes));
        }
        if !output_changes.is_empty() {
            self.record_output_changes(Some(output_changes));
        }
        // Release every fence barrier only after the changes coalesced into
        // this event have been recorded. Firing earlier would let a waiter
        // snapshot the generation before a same-event change was journaled and
        // wrongly conclude nothing changed.
        for token in fence_tokens {
            self.release_fence(&token);
        }
    }

    fn snapshot_since(&self, since: Option<&ChangePosition>) -> ChangeSnapshot {
        let journal = self
            .journal
            .lock()
            .expect("change tracker journal lock poisoned");
        let position = ChangePosition {
            instance_id: self.instance_id.clone(),
            source_generation: self.source_generation.load(Ordering::Acquire),
            output_generation: self.output_generation.load(Ordering::Acquire),
        };
        let same_instance = since.filter(|since| since.instance_id == self.instance_id);
        let source_changes = same_instance.and_then(|since| {
            changes_since(
                &journal.source,
                since.source_generation,
                position.source_generation,
            )
        });
        let output_changes = same_instance.and_then(|since| {
            changes_since(
                &journal.output,
                since.output_generation,
                position.output_generation,
            )
        });
        ChangeSnapshot {
            position,
            source_changes,
            output_changes,
        }
    }

    fn record_source_changes(&self, paths: Option<BTreeSet<String>>) {
        let mut journal = self
            .journal
            .lock()
            .expect("change tracker journal lock poisoned");
        let generation = self.source_generation.fetch_add(1, Ordering::AcqRel) + 1;
        push_record(&mut journal.source, generation, paths);
    }

    fn record_output_changes(&self, paths: Option<BTreeSet<String>>) {
        let mut journal = self
            .journal
            .lock()
            .expect("change tracker journal lock poisoned");
        let generation = self.output_generation.fetch_add(1, Ordering::AcqRel) + 1;
        push_record(&mut journal.output, generation, paths);
    }

    fn release_fence(&self, token: &str) {
        if let Some(send) = self
            .fences
            .lock()
            .expect("change tracker fence lock poisoned")
            .remove(token)
        {
            let _ = send.send(());
        }
    }

    fn refresh_source_watcher(self: &Arc<Self>) -> Result<()> {
        let current = root_fingerprint(&self.workspace)?;
        let mut prior = self
            .root_fingerprint
            .lock()
            .expect("change tracker root fingerprint lock poisoned");
        let lost = self.watch_lost.swap(false, Ordering::AcqRel);
        if *prior == current && !lost {
            return Ok(());
        }
        let refreshed = self.replace_source_watcher();
        if refreshed.is_err() {
            self.watch_lost.store(true, Ordering::Release);
            return refreshed;
        }
        *prior = current;
        self.record_source_changes(None);
        Ok(())
    }

    fn replace_source_watcher(self: &Arc<Self>) -> Result<()> {
        let callback_state = Arc::clone(self);
        let mut watcher = source_watcher(move |event| {
            callback_state.handle_event(event);
        })
        .context("refreshing filesystem change tracker")?;
        watch_sources(&mut watcher, &self.workspace)?;
        for output in self
            .watched_outputs
            .lock()
            .expect("change tracker output set lock poisoned")
            .keys()
        {
            watch_output(&mut watcher, output)?;
        }
        *self
            .source_watcher
            .lock()
            .expect("change tracker watcher lock poisoned") = Some(watcher);
        Ok(())
    }

    fn ensure_fence_watch(&self) -> Result<()> {
        let directory = self.workspace.join(".struo").join("watch-fences");
        if directory.is_dir() {
            return Ok(());
        }
        std::fs::create_dir_all(&directory).context("recreating change tracker fence directory")?;
        let mut watched_outputs = self
            .watched_outputs
            .lock()
            .expect("change tracker output set lock poisoned");
        let mut watcher = self
            .source_watcher
            .lock()
            .expect("change tracker watcher lock poisoned");
        let watcher = watcher
            .as_mut()
            .context("filesystem change tracker is not initialized")?;
        for output in watched_outputs.keys() {
            let _ = watcher.unwatch(output);
        }
        watched_outputs.clear();
        watcher
            .watch(&directory, RecursiveMode::Recursive)
            .context("restoring change tracker fence watch")?;
        self.record_source_changes(None);
        Ok(())
    }

    fn track_outputs(&self, outputs: &[String]) -> Result<()> {
        let mut watched_outputs = self
            .watched_outputs
            .lock()
            .expect("change tracker output set lock poisoned");
        let mut watcher = self
            .source_watcher
            .lock()
            .expect("change tracker watcher lock poisoned");
        let watcher = watcher
            .as_mut()
            .context("build output change tracker is not initialized")?;
        // Watch the directory a target's outputs live in, not each output.
        //
        // A build replaces its outputs, which gives each of them a new inode
        // and forces the watch to be re-pointed. The directory holding them is
        // not replaced, so watching it re-points nothing on an ordinary build,
        // and it still reports every write beneath it by path. The saving is
        // not in the number of watches but in how rarely the list changes: see
        // below for why changing it at all is expensive.
        let roots = outputs
            .iter()
            .filter_map(|output| self.output_watch_root(output))
            .collect::<BTreeSet<_>>();
        for path in roots {
            if !path.exists() {
                continue;
            }
            // On Linux an inotify watch is bound to the inode, so replacing a
            // watched output by rename reports the first replacement and then
            // leaves the watch on the dead inode. Without re-pointing it, a
            // later replacement of the same output would go unobserved and an
            // unchanged receipt could certify a stale output.
            //
            // Re-register only when the identity actually moved. Doing it
            // unconditionally churned the watch on every barrier, and because
            // macOS FSEvents is driven by one stream over the whole watch
            // list, every change to that list tears the stream down and
            // rebuilds it. The fence write that immediately follows then raced
            // the restart and its event was dropped, so the barrier waited out
            // its full timeout and callers silently lost the incremental path.
            let identity = OutputIdentity::of(&path);
            if watched_outputs.get(&path) == Some(&identity) {
                continue;
            }
            if watched_outputs.contains_key(&path) {
                let _ = watcher.unwatch(&path);
            }
            watch_output(watcher, &path)?;
            watched_outputs.insert(path, identity);
        }
        Ok(())
    }

    /// The directory under the build output tree that holds `output`.
    ///
    /// One level below the output root, which is where a target's outputs live
    /// together. `None` for anything outside the output tree, which this
    /// tracker does not watch as an output.
    fn output_watch_root(&self, output: &str) -> Option<PathBuf> {
        let out = self.workspace.join(".struo").join("out");
        let path = self.workspace.join(output);
        let relative = path.strip_prefix(&out).ok()?;
        let first = relative.components().next()?;
        Some(out.join(first))
    }

    fn remove_fence(&self, token: &str) {
        self.fences
            .lock()
            .expect("change tracker fence lock poisoned")
            .remove(token);
    }
}

/// Filesystem identity of a watched output, used to tell "same file" from
/// "replaced by a rename" without re-registering the watch every time.
///
/// `None` for a path that cannot be stat'd, which compares unequal to a
/// known identity so a vanished output is always re-registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputIdentity(Option<(u64, u64)>);

impl OutputIdentity {
    fn of(path: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self(
            std::fs::metadata(path)
                .ok()
                .map(|metadata| (metadata.dev(), metadata.ino())),
        )
    }
}

/// A watcher that reports every change under its real workspace path.
///
/// Package managers link workspace packages into `node_modules`. Following
/// those links while registering a recursive watch reaches the package's
/// directories a second time, and inotify keeps one watch per inode, so the
/// later registration wins and edits to the real sources arrive under the
/// link's path, where no input names them. Content reached only through a
/// link is not observed; the source digest cache re-reads such paths itself.
fn source_watcher(handler: impl notify::EventHandler) -> notify::Result<RecommendedWatcher> {
    RecommendedWatcher::new(
        handler,
        notify::Config::default().with_follow_symlinks(false),
    )
}

fn watch_output(watcher: &mut RecommendedWatcher, path: &Path) -> Result<()> {
    let mode = if path.is_dir() {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    watcher
        .watch(path, mode)
        .with_context(|| format!("watching build output {}", path.display()))
}

fn watch_sources(watcher: &mut RecommendedWatcher, workspace: &Path) -> Result<()> {
    let fence_directory = workspace.join(".struo").join("watch-fences");
    std::fs::create_dir_all(&fence_directory).context("creating change tracker fence directory")?;
    watcher
        .watch(&fence_directory, RecursiveMode::Recursive)
        .context("watching change tracker fence directory")?;
    for entry in std::fs::read_dir(workspace).context("reading workspace root")? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".struo" || name == ".git" {
            continue;
        }
        let mode = if entry.file_type()?.is_dir() {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher
            .watch(&entry.path(), mode)
            .with_context(|| format!("watching source directory {}", entry.path().display()))?;
    }
    Ok(())
}

/// What the source watches are bound to. inotify binds a watch to an inode, so
/// the identity of the root and of each watched entry is part of it: a copy put
/// in place of the workspace keeps names, sizes and times, and only the inodes
/// say the watches now point at deleted files.
fn root_fingerprint(workspace: &Path) -> Result<Digest> {
    use std::os::unix::fs::MetadataExt;

    let root = std::fs::metadata(workspace).context("reading workspace root")?;
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(workspace).context("reading workspace root")? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".struo" || name == ".git" {
            continue;
        }
        let metadata = std::fs::symlink_metadata(entry.path())?;
        // Atomic saves change the parent directory's mtime without detaching its watch.
        let modified = if metadata.is_dir() {
            0
        } else {
            metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos())
        };
        entries.push((
            name,
            metadata.len(),
            modified,
            metadata.dev(),
            metadata.ino(),
        ));
    }
    entries.sort_unstable();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&root.dev().to_le_bytes());
    bytes.extend_from_slice(&root.ino().to_le_bytes());
    for (name, length, modified, device, inode) in entries {
        let name = name.to_string_lossy();
        bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&modified.to_le_bytes());
        bytes.extend_from_slice(&device.to_le_bytes());
        bytes.extend_from_slice(&inode.to_le_bytes());
    }
    Ok(Digest::of_bytes(&bytes))
}

enum TrackedArea {
    Source,
    Output,
    Ignored,
}

/// Classify a path against the fence directory without touching the journal or
/// waking any waiter. `File` carries the fence token; `Directory` is the fence
/// directory itself; `NotFence` is any other path.
#[derive(Debug)]
enum FenceClass {
    NotFence,
    Directory,
    File(String),
}

fn fence_class(relative: &Path) -> FenceClass {
    let mut components = relative.components();
    let is_fence = components
        .next()
        .is_some_and(|part| part.as_os_str() == ".struo")
        && components
            .next()
            .is_some_and(|part| part.as_os_str() == "watch-fences");
    if !is_fence {
        return FenceClass::NotFence;
    }
    match components.next().and_then(|part| part.as_os_str().to_str()) {
        Some(token) => FenceClass::File(token.to_owned()),
        None => FenceClass::Directory,
    }
}

fn tracked_area(relative: &Path) -> TrackedArea {
    let mut components = relative.components();
    match components.next().map(std::path::Component::as_os_str) {
        Some(first) if first == ".git" => TrackedArea::Ignored,
        Some(first) if first == ".struo" => {
            components.next().map_or(TrackedArea::Ignored, |part| {
                if part.as_os_str() == "out" {
                    TrackedArea::Output
                } else {
                    TrackedArea::Ignored
                }
            })
        }
        _ => TrackedArea::Source,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::commands::change_tracker::client::request_snapshot;

    /// Take a barrier snapshot, retrying a transient fence miss and
    /// failing with the underlying reason rather than a bare `unwrap` on
    /// a `None`.
    ///
    /// A single fence can be dropped when the watcher was just rebuilt or
    /// the host is loaded, which says nothing about the behaviour under
    /// test. A cause that persists across every attempt is reported.
    async fn barrier_snapshot(
        socket: &Path,
        outputs: &[String],
        since: Option<&ChangePosition>,
    ) -> ChangeSnapshot {
        let mut last = None;
        for _ in 0..10 {
            match request_snapshot(socket, outputs, since).await {
                Ok(snapshot) => return snapshot,
                Err(error) => {
                    tracing::debug!(%error, "barrier snapshot retry");
                    last = Some(error);
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        match last {
            Some(error) => panic!("barrier snapshot failed: {error}"),
            None => panic!("barrier snapshot never ran"),
        }
    }

    /// Wait until the tracker is accepting connections, rather than
    /// merely until its socket file appears. `bind` publishes the path
    /// before the accept loop runs, so probing for existence let the
    /// test race ahead of the server. A bare connect is the cheap
    /// signal; a barrier round trip here would cost a fence wait per
    /// attempt.
    async fn wait_until_listening(socket: &Path) {
        for _ in 0..400 {
            if tokio::net::UnixStream::connect(socket).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("change tracker never began serving on {}", socket.display());
    }

    /// Barrier repeatedly against a fixed `since` until `ready` accepts
    /// the snapshot.
    ///
    /// A barrier proves the watcher has caught up with its own fence, but
    /// the fence lives in `.struo/watch-fences` while sources live
    /// elsewhere, and macOS `FSEvents` coalesces per directory with
    /// independent latency. So observing the fence does not prove a write
    /// to a *different* directory has been delivered yet. Barriers with
    /// the same `since` are idempotent and accumulate, so retrying is the
    /// correct way to assert on an eventually consistent watcher; a fixed
    /// single barrier is a coin flip on macOS.
    async fn barrier_until(
        socket: &Path,
        outputs: &[String],
        since: &ChangePosition,
        what: &str,
        mut ready: impl FnMut(&ChangeSnapshot) -> bool,
    ) -> ChangeSnapshot {
        let mut last = None;
        // Generous because it exits on the first accepting snapshot, so the
        // budget only ever costs anything when the watcher really is slow.
        for _ in 0..200 {
            match request_snapshot(socket, outputs, Some(since)).await {
                Ok(snapshot) => {
                    if ready(&snapshot) {
                        return snapshot;
                    }
                    last = Some(snapshot.position.clone());
                }
                // A transient fence miss is retryable; only a persistent
                // one should fail the test.
                Err(error) => tracing::debug!(%error, "barrier retry"),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("change tracker never observed {what}; last position {last:?}");
    }

    /// Paths reported for an area, treating "unknown" as "none named".
    ///
    /// A `None` change list means the watcher lost track and is telling
    /// callers to assume everything changed. That is a conservative
    /// signal, not a claim that a specific file moved, so a test asking
    /// "was anything in this area actually named?" must read it as empty.
    fn named(changes: Option<&Vec<String>>) -> &[String] {
        changes.map_or(&[], Vec::as_slice)
    }

    /// Barrier until two consecutive snapshots agree on the position,
    /// then return that settled snapshot.
    ///
    /// A newly registered output watch has no stable baseline: the watch
    /// only starts when a barrier first names the output, and macOS
    /// `FSEvents` can then surface a write that predates registration. So
    /// the first barrier over a fresh output may be followed by extra
    /// output generations. For a caller that costs one conservative
    /// revalidation; for a test asserting exact generation stability it
    /// is a coin flip, so settle first and assert from there.
    ///
    /// Settled means a barrier observed no new activity: the position
    /// held still across two consecutive barriers and the second reported
    /// no changes. Checking both together is what makes the quiescent
    /// invariant testable, since asserting it in a separate barrier
    /// afterwards races the next late-arriving coalesced event.
    async fn settled_snapshot(socket: &Path, outputs: &[String]) -> ChangeSnapshot {
        let mut previous = barrier_snapshot(socket, outputs, None).await;
        for _ in 0..50 {
            let next = barrier_snapshot(socket, outputs, Some(&previous.position)).await;
            if next.position == previous.position
                && next.source_changes.as_deref() == Some(&[])
                && next.output_changes.as_deref() == Some(&[])
            {
                return next;
            }
            previous = next;
        }
        panic!("change tracker never settled for outputs {outputs:?}");
    }

    #[tokio::test]
    async fn barriers_distinguish_source_and_final_output_changes() {
        let temporary = TempDir::new().unwrap();
        let workspace = temporary.path().join("workspace");
        let source_directory = workspace.join("src");
        let output = workspace.join(".struo/out/app/app");
        tokio::fs::create_dir_all(&source_directory).await.unwrap();
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(source_directory.join("main.rs"), b"one")
            .await
            .unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let socket = temporary.path().join("tracker.sock");
        let server_workspace = workspace.clone();
        let server_socket = socket.clone();
        let task = tokio::spawn(async move {
            serve(&server_workspace, &server_socket).await.unwrap();
        });
        wait_until_listening(&socket).await;

        tokio::fs::write(&output, b"built").await.unwrap();
        // Settling asserts the quiescent invariant: a barrier that sees no
        // filesystem activity holds the position still and reports no
        // source or output changes.
        let initial = settled_snapshot(&socket, &[".struo/out/app/app".to_string()]).await;

        tokio::fs::write(source_directory.join("main.rs"), b"two")
            .await
            .unwrap();
        let source_changed = barrier_until(
            &socket,
            &[],
            &initial.position,
            "the source edit",
            |snapshot| snapshot.position.source_generation > initial.position.source_generation,
        )
        .await;
        // `contains` rather than equality: backends coalesce, so an edit
        // to `src/main.rs` legitimately arrives alongside an event for the
        // `src` directory that holds it. Which area a path is classified
        // into is asserted exactly, and without a filesystem, in
        // `classifies_paths_by_tracked_area`.
        assert!(named(source_changed.source_changes.as_ref()).contains(&"src/main.rs".to_string()));

        let replacement = temporary.path().join("replacement");
        tokio::fs::write(&replacement, b"three").await.unwrap();
        tokio::fs::rename(replacement, source_directory.join("main.rs"))
            .await
            .unwrap();
        barrier_until(
            &socket,
            &[],
            &source_changed.position,
            "the atomic save",
            |snapshot| {
                named(snapshot.source_changes.as_ref())
                    .iter()
                    .any(|path| path == "src/main.rs")
            },
        )
        .await;

        tokio::fs::write(&output, b"changed").await.unwrap();
        let output_changed = barrier_until(
            &socket,
            &[],
            &source_changed.position,
            "the output write",
            |snapshot| {
                snapshot.position.output_generation > source_changed.position.output_generation
            },
        )
        .await;
        assert!(named(output_changed.output_changes.as_ref())
            .contains(&".struo/out/app/app".to_string()));

        tokio::fs::remove_dir_all(workspace.join(".struo"))
            .await
            .unwrap();
        let reset = barrier_until(
            &socket,
            &[],
            &output_changed.position,
            "the `.struo` removal",
            |snapshot| {
                snapshot.position.source_generation > output_changed.position.source_generation
            },
        )
        .await;
        assert_eq!(reset.source_changes, None);

        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&output, b"rebuilt").await.unwrap();
        // Removing `.struo` dropped the output watch, so this barrier
        // registers it afresh and needs the same settling as the first.
        let rebuilt = settled_snapshot(&socket, &[".struo/out/app/app".to_string()]).await;
        tokio::fs::write(&output, b"edited").await.unwrap();
        let rebuilt_output_changed = barrier_until(
            &socket,
            &[],
            &rebuilt.position,
            "the edit to the rebuilt output",
            |snapshot| snapshot.position.output_generation > rebuilt.position.output_generation,
        )
        .await;
        let _ = rebuilt_output_changed;
        task.abort();
    }

    // Package managers link workspace packages into `node_modules`. An inotify
    // watch belongs to an inode, so following that link would re-register the
    // package's directories under the link's path, and edits to the real
    // sources would be reported where no input names them.
    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_directories_do_not_hide_changes_to_their_targets() {
        let temporary = TempDir::new().unwrap();
        let workspace = temporary.path().join("workspace");
        tokio::fs::create_dir_all(&workspace).await.unwrap();
        // Which registration of a shared inode wins depends on directory
        // order, so one link is created before its target and one after.
        tokio::fs::create_dir_all(workspace.join("node_modules"))
            .await
            .unwrap();
        std::os::unix::fs::symlink("../ui_early", workspace.join("node_modules/early")).unwrap();
        for package in ["ui_early", "ui_late"] {
            tokio::fs::create_dir_all(workspace.join(package).join("src"))
                .await
                .unwrap();
            tokio::fs::write(workspace.join(package).join("src/index.ts"), b"one")
                .await
                .unwrap();
        }
        std::os::unix::fs::symlink("../ui_late", workspace.join("node_modules/late")).unwrap();
        let socket = temporary.path().join("tracker.sock");
        let server_workspace = workspace.clone();
        let server_socket = socket.clone();
        let task = tokio::spawn(async move {
            serve(&server_workspace, &server_socket).await.unwrap();
        });
        wait_until_listening(&socket).await;
        let initial = settled_snapshot(&socket, &[]).await;

        for package in ["ui_early", "ui_late"] {
            tokio::fs::write(workspace.join(package).join("src/index.ts"), b"two")
                .await
                .unwrap();
        }
        let expected = ["ui_early/src/index.ts", "ui_late/src/index.ts"].map(String::from);
        let edited = barrier_until(
            &socket,
            &[],
            &initial.position,
            "both source edits",
            |snapshot| {
                let named = named(snapshot.source_changes.as_ref());
                expected.iter().all(|path| named.contains(path))
            },
        )
        .await;
        let _ = edited;
        task.abort();
    }

    #[tokio::test]
    async fn concurrent_restarts_cannot_replace_a_published_tracker() {
        async fn instance(socket: &Path) -> String {
            let (read, mut write) = UnixStream::connect(socket).await.unwrap().into_split();
            write
                .write_all(b"{\"command\":\"position\",\"outputs\":[]}\n")
                .await
                .unwrap();
            let mut line = String::new();
            BufReader::new(read).read_line(&mut line).await.unwrap();
            serde_json::from_str::<Response>(&line)
                .unwrap()
                .snapshot
                .unwrap()
                .position
                .instance_id
        }

        tokio::time::timeout(Duration::from_secs(5), async {
            let temporary = TempDir::new().unwrap();
            let socket = temporary.path().join("tracker.sock");
            let workspace = temporary.path().join("workspace");
            tokio::fs::create_dir(&workspace).await.unwrap();
            drop(UnixListener::bind(&socket).unwrap());

            let (ready, paused) = oneshot::channel();
            let (resume, resumed) = oneshot::channel();
            let mut first = tokio::spawn(BEFORE_STALE_UNLINK.scope(Mutex::new(Some((ready, resumed))), {
                let workspace = workspace.clone();
                let socket = socket.clone();
                async move { serve(&workspace, &socket).await }
            }));
            paused.await.unwrap();
            let mut second = tokio::spawn({
                let workspace = workspace.clone();
                let socket = socket.clone();
                async move { serve(&workspace, &socket).await }
            });
            let published = tokio::select! {
                result = &mut second => {
                    result.unwrap().unwrap();
                    None
                }
                () = wait_until_listening(&socket) => Some(instance(&socket).await),
            };
            let metadata = std::fs::symlink_metadata(&socket).unwrap();
            resume.send(()).unwrap();
            if let Some(published) = published {
                use std::os::unix::fs::MetadataExt;
                loop {
                    tokio::select! {
                        result = &mut first => {
                            assert!(result.unwrap().is_err());
                            break;
                        }
                        () = tokio::time::sleep(Duration::from_millis(1)) => {
                            if std::fs::symlink_metadata(&socket).is_ok_and(|new| new.ino() != metadata.ino()) {
                                let current = instance(&socket).await;
                                assert_eq!(published, current, "published tracker instance changed while its owner was still serving");
                            }
                        }
                    }
                }
            }
            wait_until_listening(&socket).await;
            let published = instance(&socket).await;
            serve(&workspace, &socket).await.unwrap();
            assert_eq!(instance(&socket).await, published);
            tokio::fs::remove_dir_all(&workspace).await.unwrap();
            first.await.unwrap().unwrap();
            assert!(!socket.exists());
        }).await.expect("concurrent tracker restarts did not settle");
    }

    /// A harness that replaces a checkout with a copy, as `copytree` does,
    /// keeps every top-level name, size and modification time, while every
    /// watch the tracker holds now points at a deleted inode.
    #[tokio::test]
    async fn edits_after_the_workspace_is_replaced_by_a_copy_are_reported() {
        fn populate(root: &Path, modified: std::time::SystemTime) {
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(root.join("src/lib.rs"), b"one").unwrap();
            std::fs::write(root.join("Cargo.toml"), b"[package]").unwrap();
            for path in [
                root.join("src/lib.rs"),
                root.join("Cargo.toml"),
                root.join("src"),
            ] {
                File::open(&path).unwrap().set_modified(modified).unwrap();
            }
        }

        let temporary = TempDir::new().unwrap();
        let workspace = temporary.path().join("workspace");
        let modified = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        populate(&workspace, modified);
        let socket = temporary.path().join("tracker.sock");
        let server_workspace = workspace.clone();
        let server_socket = socket.clone();
        let task = tokio::spawn(async move {
            serve(&server_workspace, &server_socket).await.unwrap();
        });
        wait_until_listening(&socket).await;
        let _ = settled_snapshot(&socket, &[]).await;

        let copy = temporary.path().join("copy");
        populate(&copy, modified);
        std::fs::create_dir_all(copy.join(".struo")).unwrap();
        std::fs::rename(&workspace, temporary.path().join("old")).unwrap();
        std::fs::rename(&copy, &workspace).unwrap();
        let replaced = settled_snapshot(&socket, &[]).await;

        tokio::fs::write(workspace.join("src/lib.rs"), b"two")
            .await
            .unwrap();
        barrier_until(
            &socket,
            &[],
            &replaced.position,
            "the edit in the replaced workspace",
            |snapshot| {
                snapshot
                    .source_changes
                    .as_ref()
                    .is_none_or(|changes| changes.iter().any(|path| path == "src/lib.rs"))
            },
        )
        .await;
        task.abort();
    }

    /// ext4 gives a new directory the inode of one that was just deleted, so a
    /// checkout that is deleted and copied again can look untouched while
    /// nothing watches it. Test directories are often on filesystems that never
    /// reuse inodes, so the deletion is reported here without happening.
    #[test]
    fn a_deleted_watch_root_is_watched_again_even_if_it_looks_untouched() {
        use notify::event::{RemoveKind, RenameMode};

        let temporary = TempDir::new().unwrap();
        let workspace = temporary.path().to_path_buf();
        std::fs::create_dir_all(workspace.join("src/deep")).unwrap();
        std::fs::create_dir_all(workspace.join(".struo/watch-fences")).unwrap();
        for (kind, path, lost) in [
            (EventKind::Remove(RemoveKind::Folder), "src", true),
            (
                EventKind::Modify(ModifyKind::Name(RenameMode::From)),
                "src",
                true,
            ),
            // The watch on `src` covers whatever comes back below it.
            (EventKind::Remove(RemoveKind::Folder), "src/deep", false),
        ] {
            let state = Arc::new(TrackerState {
                root_fingerprint: Mutex::new(root_fingerprint(&workspace).unwrap()),
                workspace: workspace.clone(),
                instance_id: "events".into(),
                source_generation: AtomicU64::new(0),
                output_generation: AtomicU64::new(0),
                journal: Mutex::new(ChangeJournal::default()),
                fences: Mutex::new(BTreeMap::new()),
                source_watcher: Mutex::new(Some(source_watcher(|_| {}).unwrap())),
                watched_outputs: Mutex::new(BTreeMap::new()),
                watch_lost: AtomicBool::new(false),
            });
            state.handle_event(Ok(Event::new(kind).add_path(workspace.join(path))));
            let reported = state.snapshot_since(None).position;

            state.register(&[]).unwrap();

            // Edits made before the new watch are unknown, not absent.
            let missed = state.snapshot_since(Some(&reported)).source_changes;
            assert_eq!(missed.is_none(), lost, "{kind:?} {path}");
            let settled = state.snapshot_since(None).position;
            state.register(&[]).unwrap();
            assert_eq!(
                state.snapshot_since(Some(&settled)).source_changes,
                Some(vec![]),
                "{kind:?} {path}"
            );
        }
    }

    #[tokio::test]
    async fn tracker_exits_after_its_workspace_is_removed() {
        let temporary = TempDir::new().unwrap();
        let workspace = temporary.path().join("workspace");
        tokio::fs::create_dir_all(&workspace).await.unwrap();
        let socket = temporary.path().join("tracker.sock");
        let server_workspace = workspace.clone();
        let server_socket = socket.clone();
        let task = tokio::spawn(async move { serve(&server_workspace, &server_socket).await });
        wait_until_listening(&socket).await;

        tokio::fs::remove_dir_all(&workspace).await.unwrap();

        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("tracker did not stop after workspace removal")
            .expect("tracker task panicked")
            .expect("tracker failed while stopping");
        assert!(!socket.exists());
    }

    #[test]
    fn classifies_paths_by_tracked_area() {
        let area = |path: &str| tracked_area(Path::new(path));

        // Anything outside `.struo` and `.git` is a source input.
        assert!(matches!(area("src/main.rs"), TrackedArea::Source));
        assert!(matches!(area("Cargo.toml"), TrackedArea::Source));
        assert!(matches!(
            area("deep/nested/file.swift"),
            TrackedArea::Source
        ));
        // A directory named `.struo` further down is not the workspace one.
        assert!(matches!(area("vendor/.struo/out/x"), TrackedArea::Source));

        // Only `.struo/out` holds build outputs, root included.
        assert!(matches!(area(".struo/out/app/app"), TrackedArea::Output));
        assert!(matches!(area(".struo/out"), TrackedArea::Output));

        // The rest of `.struo` is cache and runtime state, and `.git` is
        // never an input.
        assert!(matches!(area(".struo/cache/blob"), TrackedArea::Ignored));
        assert!(matches!(area(".struo"), TrackedArea::Ignored));
        assert!(matches!(area(".git/HEAD"), TrackedArea::Ignored));
    }

    #[test]
    fn classifies_fence_paths_and_extracts_tokens() {
        let class = |path: &str| fence_class(Path::new(path));

        match class(".struo/watch-fences/abc-123") {
            FenceClass::File(token) => assert_eq!(token, "abc-123"),
            other => panic!("expected a fence file, got {other:?}"),
        }
        assert!(matches!(
            class(".struo/watch-fences"),
            FenceClass::Directory
        ));

        // Fences must never be mistaken for tracked changes, and a
        // similarly named path outside `.struo` is not a fence.
        assert!(matches!(class(".struo/out/app/app"), FenceClass::NotFence));
        assert!(matches!(class("src/main.rs"), FenceClass::NotFence));
        assert!(matches!(class("watch-fences/abc"), FenceClass::NotFence));
    }

    #[test]
    fn access_filter_preserves_mutations_unknown_events_and_rescans() {
        use notify::event::{CreateKind, Flag, MetadataKind, RemoveKind, RenameMode};

        let state = || TrackerState {
            workspace: PathBuf::from("workspace"),
            instance_id: "events".into(),
            source_generation: AtomicU64::new(0),
            output_generation: AtomicU64::new(0),
            journal: Mutex::new(ChangeJournal::default()),
            fences: Mutex::new(BTreeMap::new()),
            source_watcher: Mutex::new(None),
            watched_outputs: Mutex::new(BTreeMap::new()),
            root_fingerprint: Mutex::new(Digest::of_bytes(b"")),
            watch_lost: AtomicBool::new(false),
        };
        let event = |kind| {
            Event::new(kind)
                .add_path(PathBuf::from("workspace/input"))
                .add_path(PathBuf::from("workspace/.struo/out/product"))
                .add_path(PathBuf::from("workspace/.struo/watch-fences/token"))
        };
        for (kind, changed) in [
            (EventKind::Access(AccessKind::Read), false),
            (EventKind::Access(AccessKind::Open(AccessMode::Any)), false),
            (
                EventKind::Access(AccessKind::Open(AccessMode::Write)),
                false,
            ),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Read)),
                false,
            ),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Execute)),
                false,
            ),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Write)),
                true,
            ),
            (EventKind::Access(AccessKind::Close(AccessMode::Any)), true),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Other)),
                true,
            ),
            (EventKind::Access(AccessKind::Any), true),
            (EventKind::Access(AccessKind::Other), true),
            (EventKind::Any, true),
            (EventKind::Other, true),
            (EventKind::Create(CreateKind::File), true),
            (EventKind::Remove(RemoveKind::File), true),
            (
                EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
                true,
            ),
            (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), true),
        ] {
            let state = state();
            let initial = state.snapshot_since(None).position;
            let (send, mut receive) = oneshot::channel();
            state.fences.lock().unwrap().insert("token".into(), send);
            state.handle_event(Ok(event(kind)));
            receive.try_recv().expect("fence was not released");
            let snapshot = state.snapshot_since(Some(&initial));
            assert_eq!(
                snapshot.source_changes,
                Some(if changed {
                    vec!["input".into()]
                } else {
                    vec![]
                }),
                "{kind:?}"
            );
            assert_eq!(
                snapshot.output_changes,
                Some(if changed {
                    vec![".struo/out/product".into()]
                } else {
                    vec![]
                }),
                "{kind:?}"
            );
        }
        for event in [
            Ok(event(EventKind::Access(AccessKind::Read)).set_flag(Flag::Rescan)),
            Ok(Event::new(EventKind::Access(AccessKind::Read))),
            Err(notify::Error::generic("watcher failed")),
        ] {
            let state = state();
            let initial = state.snapshot_since(None).position;
            state.handle_event(event);
            let snapshot = state.snapshot_since(Some(&initial));
            assert_eq!(snapshot.source_changes, None);
            assert_eq!(snapshot.output_changes, None);
            assert_eq!(snapshot.position.source_generation, 1);
            assert_eq!(snapshot.position.output_generation, 1);
        }
    }
}
