use super::{descriptors, invalid};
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
    // Seatbelt cannot observe reads that succeed, so a traced command runs
    // untraced and leaves no record.
    _trace: Option<&crate::access_trace::tracked::TraceDir>,
) -> io::Result<Command> {
    if !network.is_denied() {
        return Err(invalid(
            "read-only execution currently requires network denial to prevent write delegation",
        ));
    }
    let scratch = scratch
        .to_str()
        .ok_or_else(|| invalid("Seatbelt scratch path must be UTF-8"))?;
    if scratch.chars().any(char::is_control) {
        return Err(invalid(
            "Seatbelt scratch path cannot contain control characters",
        ));
    }
    let scratch = scratch.replace('\\', "\\\\").replace('"', "\\\"");
    // Unix sockets and Mach lookups must stay denied to prevent delegation.
    let bind = if allow_network_bind {
        " (allow network-bind)"
    } else {
        ""
    };
    let profile = format!(
        "(version 1) (deny default) (allow file-read*) (allow process-exec) (allow process-fork) (allow sysctl-read) (allow file-write-data (literal \"/dev/null\")) (allow file-write* (subpath \"{scratch}\")){bind}"
    );
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", &profile, "--", helper]);
    #[cfg(not(test))]
    command.args(args);
    #[cfg(test)]
    command.args(["--exact", super::TEST_HELPER, "--nocapture"]);
    #[cfg(test)]
    let _ = args;
    descriptors::arm(&mut command)?;
    Ok(command)
}
