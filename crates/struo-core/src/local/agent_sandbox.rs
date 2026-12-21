//! The sandbox for agent and candidate steps, built from an allowlist.
//!
//! Unlike the read-only sandbox, which shows all of `/` and denies every
//! socket, this one shows only the paths a step declares, plus a narrow set
//! of system paths, and reaches the network only through the step's proxy.
//! A path that isn't listed doesn't exist inside on Linux, and can't be read
//! on macOS. Callers supply the paths: toolchain kinds declare their
//! subpaths, so nothing here names a toolchain.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod reap;
#[cfg(test)]
mod tests;
mod toolchain;

/// What one sandboxed step may see and reach.
#[derive(Debug, Clone)]
pub struct SandboxProfile {
    /// Paths visible read-only, such as toolchain subpaths and declared
    /// inputs, in addition to [`system_paths`].
    pub read_only: Vec<PathBuf>,
    /// Paths visible and writable, such as the step's worktree.
    pub writable: Vec<PathBuf>,
    /// A fresh, empty, caller-owned directory with mode 0700 that becomes the
    /// step's `HOME`.
    pub home: PathBuf,
    /// A fresh, empty, caller-owned directory with mode 0700 that becomes the
    /// step's `TMPDIR`.
    pub temp: PathBuf,
    /// The step's proxy. Without it the step has no network at all.
    pub proxy: Option<SandboxProxy>,
    /// Package manager caches the step may write to through a throwaway
    /// layer, such as a toolchain's downloaded packages.
    pub caches: Vec<CacheLayer>,
}

/// A cache the step sees writable while the cache itself never changes.
/// Writes land in `scratch`, which the caller deletes when the step ends, so
/// a step can't plant a modified package for a later step or a trusted
/// build. Linux uses an overlay mount and macOS a clonefile copy; where
/// neither works, the step refuses to run rather than copying the cache.
#[derive(Debug, Clone)]
pub struct CacheLayer {
    /// The cache only trusted steps fill.
    pub source: PathBuf,
    /// A fresh, empty, canonical directory owned by the caller with mode
    /// 0700, outside every path the sandbox shows.
    pub scratch: PathBuf,
}

impl CacheLayer {
    /// Where the step sees the cache, such as the value for the tool's
    /// cache or home variable.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.scratch.join("cache")
    }
}

/// How the sandbox reaches its step proxy.
#[derive(Debug, Clone)]
pub struct SandboxProxy {
    /// The proxy's Unix socket, from [`crate::StepProxy::listen_unix`].
    pub socket: PathBuf,
    /// The proxy's loopback port. Inside the sandbox the same address is
    /// relayed to the socket, so the proxy's URLs work unchanged.
    pub port: u16,
    /// The proxy URL, set as `HTTPS_PROXY` and `HTTP_PROXY`.
    pub url: String,
}

pub use toolchain::toolchain_sandbox_paths;

/// Ends every process the step in `profile` started that is still running,
/// and fails when one survives, so a step that daemonized a child can't keep
/// changing its worktree after Struo checks it. Call it once the step's
/// command has exited and before deleting `profile.temp`.
///
/// On Linux the sandbox has its own process namespace, and the kernel ends
/// every process in it when the step's command exits, so this does nothing.
#[cfg_attr(not(target_os = "macos"), allow(clippy::unnecessary_wraps))]
pub fn reap_sandboxed_processes(profile: &SandboxProfile) -> crate::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let reaped = profile
            .temp
            .canonicalize()
            .and_then(|temp| reap::reap(&step_tag(&temp)));
        reaped.map_err(|source| crate::Error::Spawn {
            program: "sandboxed step".into(),
            source,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = profile;
        Ok(())
    }
}

/// A Mach service name only this step's sandbox allows, derived from its
/// private temporary directory, which no other step shares.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn step_tag(temp: &Path) -> String {
    let hash = blake3::hash(temp.as_os_str().as_encoded_bytes());
    format!("run.struo.step.{}", &hash.to_hex()[..32])
}

/// System paths every sandbox sees read-only: binaries, libraries, and the
/// `/etc` entries that name resolution, users, and TLS need. Missing ones
/// are skipped.
#[must_use]
pub fn system_paths() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        macos::SYSTEM_PATHS
    }
    #[cfg(not(target_os = "macos"))]
    {
        &[
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib32",
            "/lib64",
            "/libx32",
            "/etc/alternatives",
            "/etc/ca-certificates",
            "/etc/ssl",
            "/etc/pki",
            "/etc/ld.so.cache",
            "/etc/ld.so.conf",
            "/etc/ld.so.conf.d",
            "/etc/passwd",
            "/etc/group",
            "/etc/nsswitch.conf",
            "/etc/localtime",
        ]
    }
}

/// Paths inside [`system_paths`] that stay hidden: host-installed software
/// and private keys. A toolchain under one is listed in `read_only` instead.
#[cfg(not(target_os = "macos"))]
const HIDDEN_SYSTEM_PATHS: &[&str] = &[
    "/usr/local",
    "/etc/ssl/private",
    "/etc/pki/tls/private",
    "/etc/pki/CA/private",
];
#[cfg(target_os = "macos")]
const HIDDEN_SYSTEM_PATHS: &[&str] = &["/usr/local", "/private/etc/ssl/private"];

/// Every path the profile shows, shallowest first, with whether it is
/// writable. Mounting or allowing them in this order lets the deeper path
/// win, so a read-only path inside a writable one stays read-only and the
/// reverse stays writable.
fn mounts(profile: &SandboxProfile) -> Vec<(&Path, bool)> {
    let mut mounts: Vec<(&Path, bool)> = profile
        .writable
        .iter()
        .chain([&profile.home, &profile.temp])
        .map(|path| (path.as_path(), true))
        .chain(profile.read_only.iter().map(|path| (path.as_path(), false)))
        .collect();
    mounts.sort_by_key(|(path, _)| path.components().count());
    mounts
}

/// Repository and Struo state inside a writable path that stays hidden.
const HIDDEN_STATE: &[&str] = &[".git", ".struo"];

/// The command that runs `program` in `profile`. The process starts from
/// `env` alone, plus `HOME`, `TMPDIR`, and the proxy variables. Its stdin is
/// `/dev/null` and its output is piped.
pub fn sandboxed_command(
    profile: &SandboxProfile,
    program: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> crate::Result<Command> {
    let build = || -> io::Result<Command> {
        let profile = validate(profile, cwd)?;
        let mut env = env.clone();
        env.insert("HOME".into(), path_string(&profile.home)?);
        env.insert("TMPDIR".into(), path_string(&profile.temp)?);
        if let Some(proxy) = &profile.proxy {
            for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
                env.insert(name.into(), proxy.url.clone());
            }
            for name in ["NO_PROXY", "no_proxy", "ALL_PROXY", "all_proxy"] {
                env.remove(name);
            }
        }
        let spec = Spec {
            program: program.into(),
            args: args.to_vec(),
            env,
            cwd: cwd.canonicalize()?,
            writable: profile
                .writable
                .iter()
                .chain([&profile.home, &profile.temp])
                .cloned()
                .chain(profile.caches.iter().map(CacheLayer::path))
                .collect(),
            relay_port: profile.proxy.as_ref().map(|proxy| proxy.port),
        };
        let spec_path = profile.temp.join(SPEC_FILE);
        let mut command = platform_command(&profile, &spec_path)?;
        std::fs::write(&spec_path, serde_json::to_vec(&spec)?)?;
        command.env_clear();
        #[cfg(test)]
        command.env("STRUO_AGENT_SANDBOX_SPEC", &spec_path);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    };
    build().map_err(|source| crate::Error::Spawn {
        program: program.into(),
        source,
    })
}

const HELPER_VERB: &str = "__struo-agent-sandbox";
const SPEC_FILE: &str = ".struo-sandbox.json";
#[cfg(test)]
const TEST_HELPER: &str = "local::agent_sandbox::tests::helper_entry";

#[derive(serde::Serialize, serde::Deserialize)]
struct Spec {
    program: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    cwd: PathBuf,
    writable: Vec<PathBuf>,
    relay_port: Option<u16>,
}

/// Dispatch before argument parsing and before starting a runtime. The
/// executable that calls [`sandboxed_command`] must dispatch this helper.
#[doc(hidden)]
pub fn maybe_run_helper() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(HELPER_VERB)) {
        return None;
    }
    let result = args
        .next()
        .ok_or_else(|| invalid("missing sandbox helper specification".into()))
        .and_then(|path| run_helper(Path::new(&path)));
    Some(result.unwrap_or_else(|error| {
        eprintln!("struo sandbox setup failed: {error}");
        126
    }))
}

/// Inside the sandbox: restricts writes, relays the proxy port, then runs
/// the step's program and waits for it.
#[cfg(unix)]
fn run_helper(path: &Path) -> io::Result<i32> {
    use std::os::unix::process::ExitStatusExt;
    let spec: Spec = serde_json::from_slice(&std::fs::read(path)?)?;
    std::fs::remove_file(path)?;
    #[cfg(target_os = "linux")]
    {
        // The sandbox's own `/tmp` and `/dev/shm` are private, discarded
        // with it.
        let writable: Vec<&Path> = spec
            .writable
            .iter()
            .map(PathBuf::as_path)
            .chain([Path::new("/tmp"), Path::new("/dev/shm")])
            .collect();
        crate::local::read_only::landlock::restrict_writes(&writable, true)?;
        if let Some(port) = spec.relay_port {
            linux::relay(port)?;
        }
    }
    let status = std::process::Command::new(&spec.program)
        .args(&spec.args)
        .env_clear()
        .envs(&spec.env)
        .current_dir(&spec.cwd)
        .status()?;
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}

#[cfg(not(unix))]
fn run_helper(_: &Path) -> io::Result<i32> {
    Err(invalid("the agent sandbox needs Linux or macOS".into()))
}

#[cfg(target_os = "linux")]
use linux::command as platform_command;
#[cfg(target_os = "macos")]
use macos::command as platform_command;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn platform_command(_: &SandboxProfile, _: &Path) -> io::Result<Command> {
    Err(invalid(
        "the agent sandbox needs Linux or macOS; this step can't run here".into(),
    ))
}

/// Checks the profile and returns it with canonical paths.
fn validate(profile: &SandboxProfile, cwd: &Path) -> io::Result<SandboxProfile> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|home| home.canonicalize().ok())
        .ok_or_else(|| {
            invalid(
                "the sandbox needs `HOME` to name an existing directory, so it can keep it hidden"
                    .into(),
            )
        })?;
    let homes: Vec<PathBuf> = ["/home", "/root", "/Users", "/var/root"]
        .into_iter()
        .filter_map(|path| Path::new(path).canonicalize().ok())
        .chain([home])
        .collect();
    let canonical = |path: &Path| -> io::Result<PathBuf> {
        if !path.is_absolute() {
            return Err(invalid(format!(
                "sandbox path `{}` must be absolute",
                path.display()
            )));
        }
        let path = path.canonicalize()?;
        if path.parent().is_none() {
            return Err(invalid("the sandbox can't show `/`".into()));
        }
        if homes.iter().any(|home| home.starts_with(&path)) {
            return Err(invalid(format!(
                "sandbox path `{}` is or contains the home directory; list the subpaths a step needs",
                path.display()
            )));
        }
        if HIDDEN_SYSTEM_PATHS
            .iter()
            .any(|hidden| Path::new(hidden).starts_with(&path))
        {
            return Err(invalid(format!(
                "sandbox path `{}` contains a hidden system path; list the subpaths a step needs",
                path.display()
            )));
        }
        Ok(path)
    };
    let all = |paths: &[PathBuf]| -> io::Result<Vec<PathBuf>> {
        paths.iter().map(|path| canonical(path)).collect()
    };
    let mut checked = SandboxProfile {
        read_only: all(&profile.read_only)?,
        writable: all(&profile.writable)?,
        home: private_dir(&canonical(&profile.home)?)?,
        temp: private_dir(&canonical(&profile.temp)?)?,
        proxy: match &profile.proxy {
            Some(proxy) => Some(SandboxProxy {
                socket: canonical(&proxy.socket)?,
                ..proxy.clone()
            }),
            None => None,
        },
        caches: Vec::new(),
    };
    checked.caches = cache_layers(&profile.caches, &checked, &canonical)?;
    // A read-only path inside a writable one must be its direct child: the
    // agent could otherwise rename a directory between them and put its own
    // file where the protected one was.
    for path in &checked.read_only {
        let writable_parent = checked
            .writable
            .iter()
            .chain([&checked.home, &checked.temp])
            .find(|root| path.starts_with(root) && path != *root);
        if let Some(root) = writable_parent {
            if path.parent() != Some(root.as_path()) {
                return Err(invalid(format!(
                    "read-only path `{}` is nested inside writable `{}`; protect its top-level directory under `{}` instead",
                    path.display(),
                    root.display(),
                    root.display()
                )));
            }
        }
    }
    let cwd = canonical(cwd)?;
    let layers: Vec<PathBuf> = checked.caches.iter().map(CacheLayer::path).collect();
    if !checked
        .writable
        .iter()
        .chain(&checked.read_only)
        .chain([&checked.home, &checked.temp])
        .chain(&layers)
        .any(|root| cwd.starts_with(root))
    {
        return Err(invalid(format!(
            "the working directory `{}` is outside the sandbox's paths",
            cwd.display()
        )));
    }
    Ok(checked)
}

/// Checks each cache layer: a directory to read, and a private scratch the
/// sandbox can't see, which holds the layer's writes.
fn cache_layers(
    layers: &[CacheLayer],
    checked: &SandboxProfile,
    canonical: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<Vec<CacheLayer>> {
    let visible: Vec<&PathBuf> = checked
        .writable
        .iter()
        .chain(&checked.read_only)
        .chain([&checked.home, &checked.temp])
        .collect();
    layers
        .iter()
        .map(|layer| {
            let source = canonical(&layer.source)?;
            if !source.is_dir() {
                return Err(invalid(format!(
                    "cache `{}` must be a directory",
                    source.display()
                )));
            }
            if layer.scratch.canonicalize()? != layer.scratch {
                return Err(invalid(format!(
                    "cache scratch `{}` must be a canonical path",
                    layer.scratch.display()
                )));
            }
            if let Some(path) = visible
                .iter()
                .find(|path| layer.scratch.starts_with(path) || path.starts_with(&layer.scratch))
            {
                return Err(invalid(format!(
                    "cache scratch `{}` overlaps sandbox path `{}`",
                    layer.scratch.display(),
                    path.display()
                )));
            }
            Ok(CacheLayer {
                source,
                scratch: private_dir(&layer.scratch)?,
            })
        })
        .collect()
}

fn private_dir(path: &Path) -> io::Result<PathBuf> {
    if !path.is_dir() || std::fs::read_dir(path)?.next().is_some() {
        return Err(invalid(format!(
            "`{}` must be a fresh, empty directory",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(path)?;
        if metadata.mode() & 0o777 != 0o700
            || metadata.uid() != crate::local::read_only::descriptors::uid()
        {
            return Err(invalid(format!(
                "`{}` must be owned by the caller with mode 0700",
                path.display()
            )));
        }
    }
    Ok(path.into())
}

fn path_string(path: &Path) -> io::Result<String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid(format!("sandbox path `{}` must be UTF-8", path.display())))
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
