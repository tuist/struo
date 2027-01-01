//! Starts the process that fills compiler state after a build.
//!
//! A build that leaves requests starts a detached `struo __warm-up` process and
//! exits without waiting for it. That process only gets the processor and disk
//! time nobody else wants, and stops when the next build of the workspace
//! starts.

use std::path::Path;
use std::process::Stdio;

use struo_cas::CacheProvider;
use struo_core::{ResourceLimits, Xdg};

const ENABLED_ENV: &str = "STRUO_WARM_UP";
#[cfg(target_os = "linux")]
const IOPRIO_WHO_PROCESS: libc::c_int = 1;
#[cfg(target_os = "linux")]
const IOPRIO_CLASS_IDLE: libc::c_int = 3 << 13;

pub(super) fn enabled() -> bool {
    let wanted = match std::env::var(ENABLED_ENV).ok().as_deref() {
        Some("0" | "false") => false,
        Some("1" | "true") => cfg!(any(target_os = "linux", target_os = "macos")),
        // Only Linux tells how much other programs need the processor. Without
        // that a warm-up can't pause, and slows builds in other checkouts.
        _ => cfg!(target_os = "linux"),
    };
    wanted && !struo_events_client::environment::is_ci()
}

pub(super) fn spawn_if_pending(xdg: &Xdg, workspace: &Path) {
    if !struo_core::warm_up_pending(workspace) || !enabled() {
        return;
    }
    let spawned = crate::commands::change_tracker::helper_launcher(xdg).and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        command
            .arg("-C")
            .arg(workspace)
            .arg("__warm-up")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command.spawn()
    });
    match spawned {
        Ok(child) => tracing::debug!(pid = child.id(), "started the state warm-up"),
        Err(error) => tracing::debug!(%error, "could not start the state warm-up"),
    }
}

/// Fill the requested state. Failures are logged and ignored: the next build
/// does without it.
pub(super) async fn fill(xdg: &Xdg, workspace: &Path, limits: ResourceLimits) {
    let cache = CacheProvider::open_local(xdg.struo_cas());
    if let Err(error) = struo_engine::analysis::run_warm_up(workspace, &cache, limits).await {
        tracing::warn!(error = %format!("{error:#}"), "state warm-up failed");
    }
}

/// Leave the terminal, and run this process and the commands it starts only
/// when nothing else wants the processor or the disk. Each call may be refused,
/// which costs politeness and nothing else.
#[cfg(unix)]
#[allow(unsafe_code)]
pub(crate) fn yield_to_everything() {
    // SAFETY: these calls take plain integers, and `parameters` is a live,
    // initialized value that the kernel only reads.
    unsafe {
        // Ctrl-C in the terminal is for the command the person runs next.
        libc::setsid();
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        #[cfg(target_os = "linux")]
        {
            // Linux shares the processor between sessions first, and only ranks
            // processes inside one. This ranks the session.
            let _ = std::fs::write("/proc/self/autogroup", "19");
            let parameters: libc::sched_param = std::mem::zeroed();
            libc::sched_setscheduler(0, libc::SCHED_IDLE, &raw const parameters);
            libc::syscall(
                libc::SYS_ioprio_set,
                IOPRIO_WHO_PROCESS,
                0,
                IOPRIO_CLASS_IDLE,
            );
        }
        #[cfg(target_os = "macos")]
        libc::setpriority(libc::PRIO_DARWIN_PROCESS, 0, libc::PRIO_DARWIN_BG);
    }
}
