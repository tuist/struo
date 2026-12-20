use std::io;
use std::path::Path;

use tokio::process::Command;

use super::{invalid, SandboxProfile, HIDDEN_STATE, HIDDEN_SYSTEM_PATHS};
use crate::local::read_only::descriptors;

pub(super) const SYSTEM_PATHS: &[&str] = &[
    "/usr/bin",
    "/usr/lib",
    "/usr/libexec",
    "/usr/share",
    "/bin",
    "/sbin",
    "/System/Library",
    // The dyld shared cache on macOS 13 and later.
    "/System/Volumes/Preboot/Cryptexes",
    "/Library/Apple",
    "/private/etc/ssl",
    "/private/etc/passwd",
    "/private/etc/group",
    "/private/etc/localtime",
    "/private/var/db/timezone",
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
];

/// Mach services every sandboxed process may look up: certificate trust,
/// user and group lookup, notifications, and logging. The keychain services
/// are never on it.
const MACH_SERVICES: &[&str] = &[
    "com.apple.trustd",
    "com.apple.trustd.agent",
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.notification_center",
    "com.apple.logd",
    "com.apple.diagnosticd",
];

/// Seatbelt denies reads by default and allows the same paths the Linux
/// sandbox mounts. Network is denied except the proxy's loopback port.
pub(super) fn command(profile: &SandboxProfile, spec: &Path) -> io::Result<Command> {
    let helper = std::env::current_exe()?;
    let mut rules = String::from(
        "(version 1) (deny default) (allow process-exec) (allow process-fork) \
         (allow signal (target same-sandbox)) (allow sysctl-read) \
         (allow file-read-metadata) (allow file-read* (literal \"/\")) \
         (allow file-write-data (literal \"/dev/null\"))",
    );
    let mut params = Vec::new();
    let mut param = |path: &Path| -> io::Result<String> {
        let path = path
            .to_str()
            .ok_or_else(|| invalid(format!("Seatbelt path `{}` must be UTF-8", path.display())))?;
        params.push(format!("P{}={path}", params.len()));
        Ok(format!("(param \"P{}\")", params.len() - 1))
    };
    // Hidden system paths come first, so a toolchain listed under one, such
    // as a Homebrew prefix in `/usr/local`, is allowed by a later rule.
    for path in HIDDEN_SYSTEM_PATHS {
        rules.push_str(&format!(
            " (deny file-read* (subpath {}))",
            param(Path::new(path))?
        ));
    }
    let system = SYSTEM_PATHS
        .iter()
        .map(Path::new)
        .filter(|path| path.exists())
        .chain([helper.as_path()]);
    for path in system {
        rules.push_str(&format!(" (allow file-read* (subpath {}))", param(path)?));
    }
    // Later rules win, and declared paths come shallowest first, so the
    // deeper path decides whether a nested one is writable.
    for (path, writable) in super::mounts(profile) {
        let path = param(path)?;
        if writable {
            rules.push_str(&format!(" (allow file-read* file-write* (subpath {path}))"));
        } else {
            rules.push_str(&format!(
                " (allow file-read* (subpath {path})) (deny file-write* (subpath {path}))"
            ));
        }
    }
    for root in profile.writable.iter().chain(&profile.read_only) {
        for name in HIDDEN_STATE {
            let path = param(&root.join(name))?;
            rules.push_str(&format!(" (deny file-read* file-write* (subpath {path}))"));
        }
    }
    for service in MACH_SERVICES {
        rules.push_str(&format!(" (allow mach-lookup (global-name \"{service}\"))"));
    }
    if let Some(proxy) = &profile.proxy {
        rules.push_str(&format!(
            " (allow network-outbound (remote ip \"localhost:{}\"))",
            proxy.port
        ));
    }
    let mut command = Command::new("/usr/bin/sandbox-exec");
    for value in params {
        command.arg("-D").arg(value);
    }
    command.args(["-p", &rules, "--"]).arg(&helper);
    #[cfg(not(test))]
    command.arg(super::HELPER_VERB).arg(spec);
    #[cfg(test)]
    {
        let _ = spec;
        command.args(["--exact", super::TEST_HELPER, "--nocapture"]);
    }
    descriptors::arm(&mut command)?;
    Ok(command)
}
