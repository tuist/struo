//! Original-path local confinement. The caller owns scratch for the entire run.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use crate::{NetworkPolicy, Result};

mod capture;
pub use capture::capture_read_only_command;
mod paths;
pub(crate) use paths::cwd as private_cwd;
pub use paths::{private_empty_file, private_path};

#[cfg(unix)]
#[allow(unsafe_code)]
pub(in crate::local) mod descriptors;
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(in crate::local) mod landlock;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(in crate::local) mod seccomp;
mod spec;
#[cfg(test)]
mod tests;

#[cfg(target_os = "linux")]
use linux::command as platform_command;
#[cfg(target_os = "macos")]
use macos::command as platform_command;

/// Preserve cwd and retain scratch through supervised process-group cleanup. Reject staging,
/// remote execution and access tracing. Do not change the launcher's environment:
/// the confined helper restores `env` only after installing the write policy.
/// Parent-owned redirects must consume pipes, never pass writable files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn command(
    program: &str,
    args: &[String],
    workspace_root: &Path,
    scratch_root: &Path,
    network: NetworkPolicy,
    env: &BTreeMap<String, String>,
    allow_network_bind: bool,
    trace: Option<&crate::access_trace::tracked::TraceDir>,
) -> Result<Command> {
    let build = || -> io::Result<Command> {
        validate_roots(workspace_root, scratch_root)?;
        paths::prepare_empty_file(scratch_root)?;
        let helper = struo_host_tree::program::helper()?;
        let helper = helper
            .to_str()
            .ok_or_else(|| invalid("read-only helper path must be UTF-8"))?;
        let spec_path = scratch_root.join("invocation.json");
        let spec_arg = spec_path
            .to_str()
            .ok_or_else(|| invalid("read-only scratch path must be UTF-8"))?;
        let helper_args = vec![HELPER_VERB.into(), spec_arg.into()];
        let mut command = platform_command(
            helper,
            &helper_args,
            scratch_root,
            network,
            allow_network_bind,
            trace,
        )?;
        let spec = spec::Spec {
            scratch: scratch_root.into(),
            program: paths::expand(program, scratch_root),
            args: args
                .iter()
                .map(|value| paths::expand(value, scratch_root))
                .collect(),
            env: env
                .iter()
                .map(|(key, value)| (key.clone(), paths::expand(value, scratch_root)))
                .collect(),
            seccomp: trace
                .filter(|_| cfg!(target_os = "linux"))
                .map(|_| allow_network_bind),
        };
        spec::write(&spec_path, &spec)?;
        command.env_clear();
        #[cfg(test)]
        command.env("STRUO_READ_ONLY_HELPER_SPEC", &spec_path);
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

const HELPER_VERB: &str = "__struo-original-path-read-only";
#[cfg(test)]
const TEST_HELPER: &str = "local::read_only::tests::helper_entry";

/// Dispatch before argument parsing and before starting a runtime. The executable
/// that calls `command` must dispatch this helper as well.
#[doc(hidden)]
pub fn maybe_run_helper() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let verb = args.next();
    // A command that tracks its reads starts the confinement helper under the
    // access tracer, which runs from the same executable.
    if verb.as_deref() == Some(std::ffi::OsStr::new(crate::access_trace::HELPER_VERB)) {
        return Some(crate::access_trace::run_helper(&args.collect::<Vec<_>>()).into());
    }
    if verb.as_deref() != Some(std::ffi::OsStr::new(HELPER_VERB)) {
        return None;
    }
    let result = args
        .next()
        .ok_or_else(|| invalid("missing read-only helper specification"))
        .and_then(|path| run_helper(Path::new(&path)));
    if let Err(error) = result {
        eprintln!("read-only confinement failed: {error}");
    }
    Some(126)
}

#[cfg(unix)]
fn run_helper(path: &Path) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let spec = spec::read(path)?;
    #[cfg(target_os = "linux")]
    landlock::restrict(&spec.scratch)?;
    #[cfg(target_os = "linux")]
    if let Some(allow_network_bind) = spec.seccomp {
        seccomp::install(allow_network_bind)?;
    }
    Err(std::process::Command::new(spec.program)
        .args(spec.args)
        .env_clear()
        .envs(spec.env)
        .exec())
}

#[cfg(not(unix))]
fn run_helper(_: &Path) -> io::Result<()> {
    Err(invalid(
        "read-only execution is unavailable on this platform",
    ))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

fn validate_roots(workspace: &Path, scratch: &Path) -> io::Result<()> {
    if !workspace.is_absolute() || !scratch.is_absolute() {
        return Err(invalid("read-only execution requires absolute roots"));
    }
    let workspace = workspace.canonicalize()?;
    if scratch.canonicalize()? != scratch || !workspace.is_dir() || !scratch.is_dir() {
        return Err(invalid("read-only scratch must be a canonical directory"));
    }
    if scratch.starts_with(&workspace) || workspace.starts_with(scratch) {
        return Err(invalid(
            "read-only scratch must be separate from the workspace",
        ));
    }
    if std::fs::read_dir(scratch)?.next().is_some() {
        return Err(invalid("read-only scratch must be fresh and empty"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(scratch)?;
        if metadata.mode() & 0o777 != 0o700 || metadata.uid() != descriptors::uid() {
            return Err(invalid(
                "read-only scratch must be caller-owned with mode 0700",
            ));
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn platform_command(
    _: &str,
    _: &[String],
    _: &Path,
    _: NetworkPolicy,
    _: bool,
    _: Option<&crate::access_trace::tracked::TraceDir>,
) -> io::Result<Command> {
    Err(invalid(
        "original-path read-only execution is unavailable on this platform",
    ))
}
