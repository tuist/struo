use std::fmt::Write as _;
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
    let helper = struo_host_tree::program::helper()?;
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
        let _ = write!(
            rules,
            " (deny file-read* (subpath {}))",
            param(Path::new(path))?
        );
    }
    let system = SYSTEM_PATHS
        .iter()
        .map(Path::new)
        .filter(|path| path.exists())
        .chain([helper.as_path()]);
    for path in system {
        let _ = write!(rules, " (allow file-read* (subpath {}))", param(path)?);
    }
    // Later rules win, and declared paths come shallowest first, so the
    // deeper path decides whether a nested one is writable.
    for (path, writable) in super::mounts(profile) {
        let path = param(path)?;
        if writable {
            let _ = write!(rules, " (allow file-read* file-write* (subpath {path}))");
        } else {
            let _ = write!(
                rules,
                " (allow file-read* (subpath {path})) (deny file-write* (subpath {path}))"
            );
        }
    }
    for layer in &profile.caches {
        clone(&layer.source, &layer.path())?;
        let path = param(&layer.path())?;
        let _ = write!(rules, " (allow file-read* file-write* (subpath {path}))");
    }
    for root in profile.writable.iter().chain(&profile.read_only) {
        for name in HIDDEN_STATE {
            let path = param(&root.join(name))?;
            let _ = write!(rules, " (deny file-read* file-write* (subpath {path}))");
        }
    }
    // Marks the step's processes for `reap_sandboxed_processes`. Nothing
    // provides the service, so allowing it grants nothing.
    let _ = write!(
        rules,
        " (allow mach-lookup (global-name \"{}\"))",
        super::step_tag(&profile.temp)
    );
    for service in MACH_SERVICES {
        let _ = write!(rules, " (allow mach-lookup (global-name \"{service}\"))");
    }
    if let Some(proxy) = &profile.proxy {
        let _ = write!(
            rules,
            " (allow network-outbound (remote ip \"localhost:{}\"))",
            proxy.port
        );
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

/// Clones `source` to `destination` with copy-on-write, which needs APFS.
/// Struo refuses rather than copying the whole cache.
#[allow(unsafe_code)]
fn clone(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let source = std::ffi::CString::new(source.as_os_str().as_bytes())?;
    let target = std::ffi::CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: both pointers are NUL-terminated strings that outlive the call.
    if unsafe { libc::clonefile(source.as_ptr(), target.as_ptr(), 0) } != 0 {
        let error = io::Error::last_os_error();
        return Err(invalid(format!(
            "cloning the cache `{}` failed ({error}); cache layers need APFS, and Struo doesn't fall back to copying",
            destination.display()
        )));
    }
    Ok(())
}
