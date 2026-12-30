//! Each local action runs as the leader of its own process group, so stopping
//! the action stops everything it started, not just the direct child.
//!
//! [`GroupChild`] owns the spawned leader and keeps it unreaped until the
//! action is done with its group: leader exit is observed without reaping it,
//! so the zombie leader stays a member of the group and the group id cannot be
//! reused while Struo may still signal it. Only [`GroupChild::reap`] reaps: it
//! waits for the leader to exit with the group still registered, kills what
//! is left of the group, then unregisters it and reaps. Dropping the handle
//! before that
//! (cancellation, a timeout, a capture error) sends `SIGKILL` to the group and
//! unregisters it before the leader can be reaped.
//!
//! Live groups are recorded in the [`registry`], which a termination handler
//! walks through [`signal_action_process_groups`].

mod blocking;
pub use blocking::wait_bounded_command;
#[cfg(target_os = "linux")]
pub use blocking::BlockingChild;
#[cfg(target_os = "linux")]
mod lasting;
mod leader;
#[cfg(any(
    target_os = "macos",
    all(feature = "linux-posix-spawn", target_os = "linux", target_env = "gnu")
))]
mod native;
mod registry;
mod sys;

#[cfg(all(test, unix))]
mod tests;

use std::process::ExitStatus;

#[cfg(test)]
use tokio::process::Child;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

use leader::Leader;

/// A spawned action leader together with its process group.
///
/// On Unix the leader heads a new process group registered for signal
/// forwarding, and every kill reaches the whole group. Elsewhere there are no
/// process groups: the handle only kills the leader, so descendants it started
/// can outlive a timeout or cancellation. That is a known limitation, not a
/// guarantee this type provides.
pub struct GroupChild {
    child: Leader,
    #[cfg(unix)]
    group: Option<registry::Registration>,
}

impl GroupChild {
    /// Spawn `command` as the leader of a new process group.
    ///
    /// Termination signals are held on this thread from reserving the
    /// registry slot until the group id is published, so a handler never runs
    /// here while the slot is reserved, and a handler on another thread waits
    /// for the id instead of missing the group.
    ///
    /// # Errors
    ///
    /// Fails when the command cannot be spawned, when the signal table is
    /// full, or when Struo is already exiting after a termination signal.
    pub fn spawn(command: &mut Command) -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            let held = sys::TerminationSignalsHeld::new()?;
            let mut group = registry::Registration::reserve()?;
            command.process_group(0);
            held.restore_in_child(command);
            command.kill_on_drop(true);
            let child = start(command, &held)?;
            group.assign(child.id())?;
            drop(held);
            Ok(Self {
                child: Leader::Tokio(child),
                group: Some(group),
            })
        }
        #[cfg(not(unix))]
        {
            command.kill_on_drop(true);
            Ok(Self {
                child: Leader::Tokio(command.spawn()?),
            })
        }
    }

    /// The leader, for tests. Waiting on it directly would reap it while the
    /// group is still registered, so callers take the pipes with
    /// [`GroupChild::take_stdout`] and its siblings instead.
    #[cfg(test)]
    pub(crate) fn child(&mut self) -> &mut Child {
        self.child.tokio()
    }

    /// The leader's stdin pipe, if it was piped and not taken yet.
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.take_stdin()
    }

    /// The leader's stdout pipe, if it was piped and not taken yet.
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.take_stdout()
    }

    /// The leader's stderr pipe, if it was piped and not taken yet.
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.take_stderr()
    }

    /// Resolve once the leader has exited, without reaping it.
    ///
    /// # Errors
    ///
    /// Fails when the leader's state cannot be observed.
    pub async fn exited(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            match self.group.as_ref() {
                Some(group) => group.exited().await,
                None => self.child.wait().await.map(drop),
            }
        }
        #[cfg(not(unix))]
        {
            self.child.wait().await.map(drop)
        }
    }

    /// Kill every process in the group (only the leader outside Unix).
    pub fn kill_group(&mut self) {
        #[cfg(unix)]
        if let Some(group) = &self.group {
            group.kill();
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.start_kill();
        }
    }

    /// Wait for the leader to exit, kill every process still in its group,
    /// then unregister the group and reap the leader. An action does not
    /// outlive its leader, so background processes it left behind are killed
    /// even when the caller never called [`GroupChild::kill_group`]. The group
    /// stays registered until the leader has exited, so dropping this future
    /// (cancellation) still kills the whole group. Processes that left the
    /// group are not reached.
    ///
    /// # Errors
    ///
    /// Fails when the leader's exit cannot be observed or it cannot be
    /// waited on. The group stays registered when observing its exit fails.
    pub async fn reap(&mut self) -> std::io::Result<ExitStatus> {
        #[cfg(unix)]
        if let Some(group) = &self.group {
            group.exited().await?;
            group.kill();
            self.group = None;
        }
        self.child.wait().await
    }
}

impl Drop for GroupChild {
    /// Kill and unregister the group here, before the `child` field drops:
    /// Tokio reaps an exited child when its handle drops, and the group must
    /// leave the registry before its id can be released.
    fn drop(&mut self) {
        self.kill_group();
        #[cfg(unix)]
        {
            self.group = None;
        }
    }
}

/// Spawn a sandboxed command that is not an action, so it gets no process
/// group of its own.
///
/// # Errors
///
/// Fails when the command cannot be spawned.
pub fn spawn_sandboxed_command(command: &mut Command) -> std::io::Result<tokio::process::Child> {
    #[cfg(unix)]
    {
        let held = sys::TerminationSignalsHeld::new()?;
        held.restore_in_child(command);
        start(command, &held)
    }
    #[cfg(not(unix))]
    {
        command.spawn()
    }
}

#[cfg(unix)]
fn start(
    command: &mut Command,
    held: &sys::TerminationSignalsHeld,
) -> std::io::Result<tokio::process::Child> {
    #[cfg(target_os = "linux")]
    if lasting::needed(command.as_std()) {
        return lasting::spawn(command, held);
    }
    let _ = held;
    command.spawn()
}

/// Prepare to start processes from inside a program that is not Struo. Call it
/// on a Tokio runtime, before the first of them.
///
/// A program may ignore `SIGCHLD`, as the Erlang VM does. The system then
/// discards the status of a child that exits, and waiting for it fails. Tokio's
/// handler ends that, but Tokio installs it only when something first waits. It
/// also leaves out the flag that keeps a handler off the stacks such a program
/// manages itself, which Erlang's schedulers need.
///
/// # Errors
///
/// Fails without a Tokio runtime that handles signals.
pub fn prepare_embedding() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        static PREPARED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if PREPARED.get().is_none() {
            // The handler stays once the stream is gone.
            drop(tokio::signal::unix::signal(
                tokio::signal::unix::SignalKind::child(),
            )?);
            sys::handle_child_exits_on_alternate_stack()?;
            let _ = PREPARED.set(());
        }
    }
    Ok(())
}

/// Send `signal` to every live action process group, then refuse to spawn
/// further local actions.
///
/// Action groups do not receive terminal signals aimed at Struo's own process
/// group, so a termination handler calls this before the process exits.
/// Async-signal-safe: it only touches atomics and calls `killpg` and
/// `sched_yield`. It waits for a group that is being spawned to publish its
/// id, and a spawn that starts after this call fails instead of starting a
/// group the exiting process would leave behind.
#[cfg(unix)]
pub fn signal_action_process_groups(signal: libc::c_int) {
    registry::terminate_all(signal);
}

/// Stop every live action process group where it is, or let it go on. A paused
/// action keeps its memory and can still be killed.
#[cfg(unix)]
pub fn pause_action_process_groups(paused: bool) {
    registry::signal_all(if paused { libc::SIGSTOP } else { libc::SIGCONT });
}

/// From now on, have Linux kill the leader of each action when this process
/// ends in any way, `SIGKILL` included. Commands the leader started run on.
#[cfg(target_os = "linux")]
pub fn kill_actions_with_process() {
    lasting::die_with_process();
}

#[cfg(unix)]
#[doc(hidden)]
pub fn registered(pgid: u32) -> bool {
    libc::pid_t::try_from(pgid).is_ok_and(registry::registered)
}
