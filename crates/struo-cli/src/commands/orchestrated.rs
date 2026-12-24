//! Run a command against this worktree on the orchestrator, a machine next to
//! the remote workers. `build --remote` and `test --remote` use it when the
//! workspace names one, and `exec --orchestrator` runs any command there.
//!
//! The worktree is mirrored to the orchestrator, the command runs there, and its
//! output and exit code come back. A build started this way talks to the
//! cache and the workers from inside their network, so this computer only
//! sends its changes and receives the output. The orchestrator is kept for the next
//! run, which then sends only what changed, until its lifetime ends.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use struo_core::{ActionOutputStream, Orchestrator, OrchestratorCommand, OrchestratorExit, Xdg};

use crate::cli::{exit_from, Output};
use crate::termination::{SignalWatcher, Termination};

mod forward;
mod provider;
mod receive;
mod worktree;

pub(crate) use forward::{forward, wanted, BRANCH, REVISION};
pub(crate) use provider::provider;
pub(crate) use receive::{collect, receive, ReceiveArgs};
use worktree::Snapshot;

/// Directory on the orchestrator that holds everything this module puts there. Unlike
/// `/tmp`, `/var/tmp` is on disk, so a worktree and its build products do not
/// take the memory of a small machine.
const ROOT: &str = "/var/tmp/struo-orchestrator";

/// Carries a small worktree archive to the orchestrator, in base64, with the request
/// that starts the command. Providers must not store a command's environment.
const INLINE_ARCHIVE: &str = "STRUO_ORCHESTRATOR_ARCHIVE";

/// Largest archive sent that way. Linux takes at most 128 KiB in one variable.
const MAX_INLINE_ARCHIVE: u64 = 64 * 1024;

/// Set for every command on an orchestrator, so the Struo that runs there
/// builds from there and does not look for another orchestrator.
const ORCHESTRATED: &str = "STRUO_ORCHESTRATED";

/// Where a build leaves its outputs, relative to the workspace.
const OUTPUTS: &str = ".struo/out";

/// Unpack the Struo build on first use, then become it. Another run may be
/// doing the same, so the finished file is moved into place.
const START_STRUO: &str = r#"[ -x "$0" ] || { zstd -dqfo "$0.$$" "$0.zst" && chmod +x "$0.$$" && mv -f "$0.$$" "$0" && rm -f "$0.zst"; } && exec "$0" "$@""#;

/// Inputs to [`run`].
pub(crate) struct OrchestratedArgs {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Untracked files to send although they look like credentials.
    pub send: Vec<String>,
    /// Paths, relative to the workspace, to bring back after the command.
    pub copy_back: Vec<String>,
    /// Bring back the build outputs that changed.
    pub outputs: bool,
    /// Delete the orchestrator once the command ends.
    pub delete: bool,
}

/// The orchestrator this worktree used last, and the files it was sent.
#[derive(Serialize, Deserialize)]
struct Remembered {
    orchestrator: String,
    /// The Struo build the orchestrator was given.
    struo: String,
    snapshot: Snapshot,
}

/// Creates and finds orchestrators of the configured provider.
pub(crate) trait Orchestrators: Sync {
    fn create(&self) -> futures::future::BoxFuture<'_, Result<Box<dyn Orchestrator>>>;
    fn attach(&self, id: &str) -> Result<Box<dyn Orchestrator>>;
}

pub(crate) async fn run(
    workspace: &Path,
    xdg: &Xdg,
    orchestrators: &dyn Orchestrators,
    args: OrchestratedArgs,
    output: Output,
) -> Result<ExitCode> {
    ensure!(!args.argv.is_empty(), "name the command to run after `--`");
    for path in &args.copy_back {
        ensure!(
            inside(path),
            "--copy-back takes a path inside the workspace, not `{path}`"
        );
    }
    let workspace = std::fs::canonicalize(workspace)?;
    // Watching from here means an interrupt during setup stops cleanly too.
    let mut signals = SignalWatcher::install();
    let memory = xdg.state_home.join("struo/orchestrators").join(format!(
        "{}.json",
        blake3::hash(workspace.as_os_str().as_encoded_bytes()).to_hex()
    ));
    let mut session = Session {
        workspace: &workspace,
        orchestrators,
        output,
        memory,
    };
    let outcome = session.take_turn(&args, &mut signals).await;
    if let Some(caught) = signals.and_then(SignalWatcher::restore) {
        crate::termination::terminate(caught);
    }
    outcome
}

struct Session<'a> {
    workspace: &'a Path,
    orchestrators: &'a dyn Orchestrators,
    output: Output,
    memory: PathBuf,
}

enum Ended {
    Exit(OrchestratorExit),
    /// The user stopped the command, so nothing should be copied back.
    Interrupted(OrchestratorExit),
    /// The orchestrator's copy was not the one the changes were computed against.
    Stale,
    /// The orchestrator no longer exists and never started the command.
    Gone,
}

impl Session<'_> {
    /// Wait until no other run uses this worktree's orchestrator, then read the
    /// worktree, so edits made while waiting are sent too.
    async fn take_turn(
        &mut self,
        args: &OrchestratedArgs,
        signals: &mut Option<SignalWatcher>,
    ) -> Result<ExitCode> {
        let _turn = self.wait_for_turn(signals).await?;
        let started = Instant::now();
        let include = args.send.iter().cloned().collect::<BTreeSet<_>>();
        let (snapshot, withheld) = {
            let (root, include) = (self.workspace.to_path_buf(), include.clone());
            tokio::task::spawn_blocking(move || Snapshot::read(&root, &include)).await??
        };
        for path in &withheld.0 {
            let remedy = if args.outputs {
                "pass `--no-orchestrator` if the build reads it".to_owned()
            } else {
                format!("pass `--send {path}` to send it")
            };
            self.output.note(&format!(
                "not sending `{path}`, which looks like a credential; {remedy}"
            ));
        }
        tracing::debug!(
            files = snapshot.0.len(),
            elapsed_ms = started.elapsed().as_millis(),
            "read the worktree"
        );
        self.run(&snapshot, args, signals).await
    }

    async fn run(
        &mut self,
        snapshot: &Snapshot,
        args: &OrchestratedArgs,
        signals: &mut Option<SignalWatcher>,
    ) -> Result<ExitCode> {
        let struo = orchestrator_binary()?;
        let build = {
            let struo = struo.clone();
            tokio::task::spawn_blocking(move || worktree::digest(&struo)).await??
        };
        let remembered = std::fs::read(&self.memory)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Remembered>(&bytes).ok());
        let mut attempt = match remembered {
            Some(remembered) => {
                let orchestrator = self.orchestrators.attach(&remembered.orchestrator)?;
                let base = Some(&remembered.snapshot);
                // After an upgrade the orchestrator keeps its files and gets the new
                // build.
                let sent = if remembered.struo == build {
                    Ok(())
                } else {
                    let sent = send_struo(&*orchestrator, &struo, &build);
                    unless_interrupted(signals, sent).await?
                };
                let ended = match sent {
                    Ok(()) => {
                        self.command(&*orchestrator, &build, snapshot, base, args, signals)
                            .await?
                    }
                    Err(error) => gone_or(&*orchestrator, error).await?,
                };
                match ended {
                    Ended::Gone => {
                        self.output
                            .note("the last sandbox no longer exists; creating another");
                        None
                    }
                    ended => Some((orchestrator, ended)),
                }
            }
            None => None,
        };
        if attempt.is_none() {
            let started = Instant::now();
            let orchestrator = self.create(signals).await?;
            self.output.note(&format!(
                "created sandbox {} in {:.1} s",
                orchestrator.id(),
                started.elapsed().as_secs_f64()
            ));
            let first_run = async {
                let started = Instant::now();
                let sent = send_struo(&*orchestrator, &struo, &build);
                unless_interrupted(signals, sent)
                    .await?
                    .context("sending Struo to the sandbox")?;
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    "sent Struo to the orchestrator"
                );
                self.command(&*orchestrator, &build, snapshot, None, args, signals)
                    .await
            }
            .await;
            // Nothing remembers this orchestrator yet, so a failure or an interrupt
            // must not leave it running.
            match first_run {
                Ok(ended) => attempt = Some((orchestrator, ended)),
                Err(error) => {
                    self.discard(&*orchestrator).await;
                    return Err(error);
                }
            }
        }
        let (orchestrator, mut ended) = attempt.expect("an orchestrator ran the command");
        if matches!(ended, Ended::Stale) {
            ended = self
                .command(&*orchestrator, &build, snapshot, None, args, signals)
                .await?;
        }
        let (exit, interrupted) = match ended {
            Ended::Exit(exit) => (exit, false),
            Ended::Interrupted(exit) => (exit, true),
            Ended::Stale | Ended::Gone => {
                bail!("the sandbox's copy of the worktree kept changing; run the command again")
            }
        };
        self.remember(&*orchestrator, build.clone(), snapshot)?;
        self.finish(&*orchestrator, &build, (exit, interrupted), args, signals)
            .await
    }

    /// Bring files back, delete the machine if asked to, and turn how the
    /// command ended into this process's exit code.
    async fn finish(
        &self,
        orchestrator: &dyn Orchestrator,
        build: &str,
        (exit, interrupted): (OrchestratorExit, bool),
        args: &OrchestratedArgs,
        signals: &mut Option<SignalWatcher>,
    ) -> Result<ExitCode> {
        // After a failure too, since that is when reports matter most.
        let copied = if interrupted {
            Ok(())
        } else {
            let copying = async {
                self.copy_back(orchestrator, &args.copy_back).await?;
                if args.outputs {
                    self.return_outputs(orchestrator, build).await?;
                }
                Ok(())
            };
            unless_interrupted(signals, copying).await.flatten()
        };
        if args.delete {
            self.discard(orchestrator).await;
        }
        match exit {
            OrchestratorExit::Code(0) => copied.map(|()| ExitCode::SUCCESS),
            OrchestratorExit::Code(code) => {
                if let Err(error) = copied {
                    self.output.note(&format!("{error:#}"));
                }
                Ok(exit_from(code))
            }
            OrchestratorExit::Cancelled => Ok(exit_from(130)),
            OrchestratorExit::TimedOut => {
                self.output.note("the command reached its time limit");
                Ok(exit_from(124))
            }
        }
    }

    /// Hold this worktree's orchestrator until the returned file is dropped. Two runs
    /// at once would each create an orchestrator and forget one of them, or change the
    /// files under a build that is still running.
    async fn wait_for_turn(&self, signals: &mut Option<SignalWatcher>) -> Result<std::fs::File> {
        if let Some(parent) = self.memory.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let lock = std::fs::File::create(self.memory.with_extension("lock"))?;
        let mut waiting = false;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(error)) => {
                    return Err(error).context("locking the sandbox of this worktree")
                }
            }
            if !waiting {
                self.output
                    .note("waiting for another run from this worktree to leave the orchestrator");
                waiting = true;
            }
            let pause = tokio::time::sleep(std::time::Duration::from_millis(200));
            unless_interrupted(signals, pause).await?;
        }
    }

    /// Create an orchestrator. An interrupt meanwhile waits for the provider's answer,
    /// because an orchestrator nobody knows about would run until its lifetime ends.
    async fn create(&self, signals: &mut Option<SignalWatcher>) -> Result<Box<dyn Orchestrator>> {
        let mut creating = self.orchestrators.create();
        tokio::select! {
            orchestrator = &mut creating => orchestrator,
            () = interrupted(signals) => {
                if let Ok(orchestrator) = creating.await {
                    self.discard(&*orchestrator).await;
                }
                bail!("interrupted")
            }
        }
    }

    /// Send what changed since `base` and run the command, in one step on the
    /// orchestrator so nothing else can change the copy in between.
    async fn command(
        &self,
        orchestrator: &dyn Orchestrator,
        build: &str,
        snapshot: &Snapshot,
        base: Option<&Snapshot>,
        args: &OrchestratedArgs,
        signals: &mut Option<SignalWatcher>,
    ) -> Result<Ended> {
        let started = Instant::now();
        let archive = tempfile::NamedTempFile::new()?;
        let files = {
            let (root, snapshot, base) = (
                self.workspace.to_path_buf(),
                snapshot.clone(),
                base.cloned(),
            );
            let out = archive.reopen()?;
            tokio::task::spawn_blocking(move || {
                worktree::pack(&root, &snapshot, base.as_ref(), out)
            })
            .await??
        };
        let bytes = archive.as_file().metadata()?.len();
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let mut env = args.env.iter().cloned().collect::<BTreeMap<_, _>>();
        let mut remote_archive = None;
        if bytes <= MAX_INLINE_ARCHIVE {
            env.insert(
                INLINE_ARCHIVE.to_owned(),
                STANDARD.encode(std::fs::read(archive.path())?),
            );
        } else {
            let path = format!("{ROOT}/{nonce}.tar.zst");
            let sent = orchestrator.upload(archive.path(), &path);
            if let Err(error) = unless_interrupted(signals, sent).await? {
                return gone_or(orchestrator, error).await;
            }
            remote_archive = Some(path);
        }
        self.output.note(&format!(
            "sent {files} files ({}) in {:.1} s",
            size(bytes),
            started.elapsed().as_secs_f64()
        ));
        let mut launch = vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            START_STRUO.to_owned(),
            orchestrator_struo(build),
            "__orchestrator-receive".to_owned(),
            "--root".to_owned(),
            orchestrator_worktree(),
            "--nonce".to_owned(),
            nonce.clone(),
        ];
        if let Some(path) = remote_archive {
            launch.extend(["--archive".to_owned(), path]);
        }
        launch.push("--".to_owned());
        launch.extend(args.argv.iter().cloned());
        let command = OrchestratorCommand {
            argv: launch,
            cwd: None,
            env,
        };
        let id = match orchestrator.start(&command).await {
            Ok(id) => id,
            Err(error) => return gone_or(orchestrator, error).await,
        };
        let marker = receive::stale_marker(&nonce);
        let mut stale = false;
        let mut pass_on = |stream: ActionOutputStream, bytes: &[u8]| {
            if stream == ActionOutputStream::Stderr && bytes == marker.as_bytes() {
                stale = true;
                return Ok(());
            }
            let written = match stream {
                ActionOutputStream::Stdout => {
                    let mut out = std::io::stdout().lock();
                    out.write_all(bytes).and_then(|()| out.flush())
                }
                ActionOutputStream::Stderr => std::io::stderr().lock().write_all(bytes),
            };
            written.map_err(|source| struo_core::Error::Wait {
                program: "stream".to_owned(),
                source,
            })
        };
        let mut follow = orchestrator.follow(&id, &mut pass_on);
        let mut stopped = false;
        let exit = tokio::select! {
            exit = &mut follow => exit?,
            () = interrupted(signals) => {
                // The command's own cleanup and last output still arrive.
                stopped = true;
                orchestrator.cancel(&id).await?;
                (&mut follow).await?
            }
        };
        drop(follow);
        Ok(if stale {
            Ended::Stale
        } else if stopped {
            Ended::Interrupted(exit)
        } else {
            Ended::Exit(exit)
        })
    }

    async fn copy_back(&self, orchestrator: &dyn Orchestrator, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let started = Instant::now();
        let remote = format!("{ROOT}/{}.tar.zst", uuid::Uuid::new_v4().simple());
        let mut argv = vec![
            "tar".to_owned(),
            "--zstd".to_owned(),
            "-cf".to_owned(),
            remote.clone(),
            "-C".to_owned(),
            orchestrator_worktree(),
            "--".to_owned(),
        ];
        argv.extend(paths.iter().cloned());
        capture(orchestrator, argv).await?;
        let archive = tempfile::NamedTempFile::new()?;
        orchestrator.download(&remote, archive.path()).await?;
        let (root, file) = (self.workspace.to_path_buf(), archive.reopen()?);
        let wanted = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || worktree::unpack_into(file, &root, &wanted)).await??;
        self.output.note(&format!(
            "copied {} back in {:.1} s",
            paths.join(", "),
            started.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    /// Bring back the build outputs that changed since this worktree last took
    /// them, so a build leaves the same files here as one run from here.
    async fn return_outputs(&self, orchestrator: &dyn Orchestrator, build: &str) -> Result<()> {
        let started = Instant::now();
        let outputs = self.workspace.join(OUTPUTS);
        struo_core::ignore_state_directory(self.workspace)?;
        let state = self
            .memory
            .with_extension(format!("{}.outputs.json", orchestrator.id()));
        let held = {
            let (outputs, state) = (outputs.clone(), state.clone());
            tokio::task::spawn_blocking(move || Snapshot::still_held(&outputs, &state)).await?
        };
        let mut argv = vec![
            orchestrator_struo(build),
            "__orchestrator-collect".to_owned(),
            "--root".to_owned(),
            orchestrator_worktree(),
        ];
        if let Some(held) = held {
            argv.extend(["--have".to_owned(), held.identity()]);
        }
        let printed = capture(orchestrator, argv).await?;
        let archive = tempfile::NamedTempFile::new()?;
        match printed.trim().split_once(' ') {
            Some(("inline", encoded)) => {
                std::fs::write(archive.path(), STANDARD.decode(encoded)?)?;
            }
            Some(("file", path)) => orchestrator.download(path, archive.path()).await?,
            _ => bail!("the sandbox did not return the build outputs"),
        }
        let bytes = archive.as_file().metadata()?.len();
        let file = archive.reopen()?;
        let applied = tokio::task::spawn_blocking(move || {
            worktree::apply(std::io::BufReader::new(file), &outputs, &state)
        })
        .await??;
        ensure!(
            applied == worktree::Applied::Yes,
            "the build outputs changed here while they were copied back; run the build again"
        );
        tracing::debug!(
            bytes,
            elapsed_ms = started.elapsed().as_millis(),
            "returned the build outputs"
        );
        if bytes > MAX_INLINE_ARCHIVE {
            self.output.note(&format!(
                "copied the changed outputs back ({}) in {:.1} s",
                size(bytes),
                started.elapsed().as_secs_f64()
            ));
        }
        Ok(())
    }

    fn remember(
        &self,
        orchestrator: &dyn Orchestrator,
        struo: String,
        snapshot: &Snapshot,
    ) -> Result<()> {
        let bytes = serde_json::to_vec(&Remembered {
            orchestrator: orchestrator.id().to_owned(),
            struo,
            snapshot: snapshot.clone(),
        })?;
        if let Some(parent) = self.memory.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.memory, bytes).context("remembering the sandbox")
    }

    async fn discard(&self, orchestrator: &dyn Orchestrator) {
        let _ = std::fs::remove_file(&self.memory);
        if let Err(error) = orchestrator.delete().await {
            self.output.note(&format!(
                "could not delete sandbox {}, which ends with its lifetime: {error}",
                orchestrator.id()
            ));
        }
    }
}

/// Run a short command of Struo's own and return what it printed.
async fn capture(orchestrator: &dyn Orchestrator, argv: Vec<String>) -> Result<String> {
    let command = OrchestratorCommand {
        argv,
        ..OrchestratorCommand::default()
    };
    let id = orchestrator.start(&command).await?;
    let (mut printed, mut message) = (Vec::new(), Vec::new());
    let exit = orchestrator
        .follow(&id, &mut |stream, bytes| {
            match stream {
                ActionOutputStream::Stdout => printed.extend_from_slice(bytes),
                ActionOutputStream::Stderr => message.extend_from_slice(bytes),
            }
            Ok(())
        })
        .await?;
    ensure!(
        exit == OrchestratorExit::Code(0),
        "could not collect the files to copy back: {}",
        String::from_utf8_lossy(&message).trim()
    );
    Ok(String::from_utf8(printed)?)
}

/// Send the Struo build at `local`, compressed to about a third of its size.
async fn send_struo(
    orchestrator: &dyn Orchestrator,
    local: &Path,
    build: &str,
) -> struo_core::Result<()> {
    let failed = |source| struo_core::Error::FileAction {
        action: "compress",
        path: local.display().to_string(),
        source,
    };
    let compressed = tempfile::NamedTempFile::new().map_err(failed)?;
    let (input, output) = (local.to_path_buf(), compressed.reopen().map_err(failed)?);
    tokio::task::spawn_blocking(move || {
        let mut encoder = zstd::Encoder::new(output, 3)?;
        std::io::copy(&mut std::fs::File::open(input)?, &mut encoder)?;
        encoder.finish()?.flush()
    })
    .await
    .map_err(|error| failed(std::io::Error::other(error)))?
    .map_err(failed)?;
    orchestrator
        .upload(
            compressed.path(),
            &format!("{}.zst", orchestrator_struo(build)),
        )
        .await
}

/// [`Ended::Gone`] when `orchestrator` no longer exists, or else `error`. Only for
/// failures before the command started, which can safely run elsewhere.
async fn gone_or(orchestrator: &dyn Orchestrator, error: struo_core::Error) -> Result<Ended> {
    match orchestrator.is_gone().await {
        Ok(true) => Ok(Ended::Gone),
        _ => Err(error).with_context(|| format!("reaching sandbox {}", orchestrator.id())),
    }
}

/// Wait for `work`, which can stop halfway without leaving anything behind
/// that matters, or fail as soon as an interrupt arrives.
async fn unless_interrupted<T>(
    signals: &mut Option<SignalWatcher>,
    work: impl std::future::Future<Output = T>,
) -> Result<T> {
    tokio::select! {
        done = work => Ok(done),
        () = interrupted(signals) => bail!("interrupted"),
    }
}

async fn interrupted(signals: &mut Option<SignalWatcher>) {
    match signals {
        Some(signals) => {
            let _: Termination = signals.recv().await;
        }
        None => std::future::pending().await,
    }
}

/// The Struo build an orchestrator runs: `STRUO_ORCHESTRATOR_BINARY`, or this one when it runs
/// on the orchestrators' platform too.
fn orchestrator_binary() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("STRUO_ORCHESTRATOR_BINARY") {
        let path = PathBuf::from(path);
        ensure!(
            path.is_file(),
            "STRUO_ORCHESTRATOR_BINARY names `{}`, which is not a file",
            path.display()
        );
        return Ok(path);
    }
    ensure!(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        "sandboxes run linux/x86_64, which this Struo build does not; set STRUO_ORCHESTRATOR_BINARY to the linux/x86_64 build of the same release, or pass `--no-orchestrator` to build or test from this computer"
    );
    std::env::current_exe().context("finding this Struo binary")
}

fn orchestrator_struo(build: &str) -> String {
    format!("{ROOT}/struo-{}", &build[..16])
}

/// One fixed path, so tools that key their state by directory find it again.
fn orchestrator_worktree() -> String {
    format!("{ROOT}/worktree")
}

fn inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

#[allow(clippy::cast_precision_loss)]
fn size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{:.1} KB", bytes as f64 / 1e3)
    } else {
        format!("{:.1} MB", bytes as f64 / 1e6)
    }
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests;
