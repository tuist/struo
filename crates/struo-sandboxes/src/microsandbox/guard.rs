//! Removes the micro-VMs of a Struo that died before it could.
//!
//! Microsandbox keeps a guest running when the process that started it is
//! killed. Struo therefore starts one helper before its first guest and tells
//! it every guest's name. The kernel closes the helper's input when Struo
//! exits for any reason, and the helper then kills the guests that are left.

use std::io::{BufRead, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use microsandbox::{MicrosandboxError, Sandbox};
use struo_core::sandbox_support::helper_program;

const HELPER_VERB: &str = "__struo-machine-guard";

/// Lets a guest that was still starting record its process, which is how
/// Microsandbox finds it to kill it.
const SETTLE: Duration = Duration::from_secs(1);

static GUARD: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Have the guest `name` removed if this process dies first. Call it before
/// the guest starts.
pub(super) fn watch(name: &str) {
    if let Err(error) = tell_guard(name) {
        tracing::warn!(provider = "microsandbox", sandbox = name, %error, "the sandbox will outlive Struo if Struo is killed");
    }
}

fn tell_guard(name: &str) -> std::io::Result<()> {
    let mut guard = GUARD.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        let mut command = Command::new(helper_program()?);
        command
            .arg(HELPER_VERB)
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A terminal interrupt reaches Struo's whole process group.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        *guard = command.spawn()?.stdin.take();
    }
    let Some(input) = guard.as_mut() else {
        return Err(std::io::Error::other("the helper has no input"));
    };
    let told = writeln!(input, "{name}");
    if told.is_err() {
        *guard = None;
    }
    told
}

/// Run the helper when this process was started as one.
pub fn maybe_run_helper() -> Option<i32> {
    if std::env::args_os().nth(1)? != HELPER_VERB {
        return None;
    }
    let names: Vec<String> = std::io::stdin()
        .lock()
        .lines()
        .map_while(Result::ok)
        .collect();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Some(1);
    };
    let removed = runtime.block_on(async {
        tokio::time::sleep(SETTLE).await;
        futures::future::join_all(names.iter().map(|name| remove(name))).await
    });
    Some(i32::from(removed.iter().any(Result::is_err)))
}

async fn remove(name: &str) -> Result<(), MicrosandboxError> {
    let mut sandbox = match Sandbox::get(name).await {
        Ok(sandbox) => sandbox,
        // Struo removed it itself.
        Err(MicrosandboxError::SandboxNotFound(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    sandbox.kill().await?;
    sandbox.remove().await
}
