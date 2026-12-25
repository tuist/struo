use super::{descriptors, invalid, landlock, seccomp};
use crate::NetworkPolicy;
use std::io;
use std::path::Path;
use tokio::process::Command;

pub(super) fn command(
    helper: &str,
    args: &[String],
    scratch: &Path,
    network: NetworkPolicy,
    allow_network_bind: bool,
    trace: Option<&crate::access_trace::tracked::TraceDir>,
) -> io::Result<Command> {
    if !network.is_denied() {
        return Err(invalid(
            "read-only execution currently requires network denial to prevent write delegation",
        ));
    }
    landlock::require()?;
    let executable = ["/usr/bin/bwrap", "/bin/bwrap"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .ok_or_else(|| {
            invalid("read-only execution requires bubblewrap; no unconfined fallback")
        })?;
    let mut command = Command::new(executable);
    command.args([
        "--die-with-parent",
        "--unshare-all",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--ro-bind",
        "/proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/run",
    ]);
    command.arg("--bind").arg(scratch).arg(scratch);
    command.args(["--ro-bind", helper, "/run/struo-read-only-helper"]);
    descriptors::arm(&mut command)?;
    // A traced command runs under the tracer, which bubblewrap's filter would
    // deny `ptrace`; the helper the tracer starts installs the same filter
    // before running the command instead.
    if let Some(trace) = trace {
        command.arg("--bind").arg(trace.path()).arg(trace.path());
        command.args(["--", "/run/struo-read-only-helper"]);
        command
            .arg(crate::access_trace::HELPER_VERB)
            .arg(trace.spec())
            .args(["--", "/run/struo-read-only-helper"]);
    } else {
        seccomp::attach(&mut command, scratch, allow_network_bind)?;
        command.args(["--", "/run/struo-read-only-helper"]);
    }
    #[cfg(not(test))]
    command.args(args);
    #[cfg(test)]
    command.args(["--exact", super::TEST_HELPER, "--nocapture"]);
    #[cfg(test)]
    let _ = args;
    Ok(command)
}
