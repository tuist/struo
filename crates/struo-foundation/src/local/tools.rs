use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use tokio::process::Command;

use crate::NetworkPolicy;

pub const POLICY: &str = "STRUO_TOOL_SANDBOX_V4";
pub const LEGACY_POLICY: &str = "STRUO_TOOL_SANDBOX_V3";

pub fn program_libraries() -> impl Iterator<Item = String> {
    [
        "/lib".to_owned(),
        "/lib64".to_owned(),
        format!("/lib/{}-linux-gnu", std::env::consts::ARCH),
    ]
    .into_iter()
    .map(|dir| format!("{dir}/libstdc++.so.6"))
    .filter(|path| cfg!(target_os = "linux") && Path::new(path).is_file())
}

/// Resolve an isolated entry point without searching the caller's PATH.
fn runtime_path(program: &str) -> io::Result<String> {
    if program.contains('/') {
        return Ok(program.to_owned());
    }
    ["/bin", "/usr/bin", "/usr/local/bin"]
        .iter()
        .map(|dir| format!("{dir}/{program}"))
        .find(|path| Path::new(path).is_file())
        .ok_or_else(|| io::Error::other(format!("missing isolated runtime: {program}")))
}

pub fn image_runtime(executor: crate::Executor) -> bool {
    matches!(executor, crate::Executor::Tuist | crate::Executor::Docker)
}

/// Image-bound executors key their own runtime. Elsewhere the coordinator
/// records these files and the launcher checks their contents before use.
pub fn tool_runtime_files(
    program: &str,
    remote: Option<&crate::RemoteExecution>,
) -> io::Result<Vec<String>> {
    if remote.is_some_and(|binding| crate::Executor::from_binding(binding).is_ok_and(image_runtime))
    {
        return Ok(Vec::new());
    }
    let mut paths = vec!["/bin/sh".to_string()];
    if cfg!(target_os = "macos") {
        paths.push("/bin/bash".into());
    }
    if crate::execution_tool::ExecutionTool::find(program)
        .map_err(io::Error::other)?
        .iter()
        .any(|(marker, _)| marker == program)
    {
        paths.push(program.into());
        return Ok(paths);
    }
    let entry = runtime_path(program)?;
    if Path::new(&entry).is_absolute() && !paths.contains(&entry) {
        paths.push(entry);
    }
    Ok(paths)
}

/// Content digest of a declared runtime directory, which the policy writes
/// with a trailing slash. Each tree is hashed once per process and stat
/// description, so a build that launches many actions with the same compiler
/// reads it once. A local build also reuses the digest graph analysis
/// recorded in the workspace, without writing to it.
fn tree_sha256_hex(root: &Path, directory: &Path) -> io::Result<String> {
    static KNOWN: std::sync::Mutex<BTreeMap<(std::path::PathBuf, String), String>> =
        std::sync::Mutex::new(BTreeMap::new());
    let key = (
        directory.to_owned(),
        struo_host_tree::tree_stat_fingerprint(directory)?,
    );
    if let Some(digest) = KNOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return Ok(digest.clone());
    }
    let identities = root.join(".struo/host-tree-identities");
    let compute = || struo_host_tree::runtime_tree_sha256_hex(directory);
    let digest = if identities.is_dir() {
        use sha2::Digest as _;
        let slot = hex::encode(sha2::Sha256::digest(directory.to_string_lossy().as_bytes()));
        struo_host_tree::TreeDigestCache::open(identities.join(slot)).digest(
            "runtime-tree",
            directory,
            compute,
        )?
    } else {
        compute()?
    };
    KNOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, digest.clone());
    Ok(digest)
}

pub fn command(
    root: &Path,
    guard: &[String],
    program: &str,
    args: &[String],
    helpers: &str,
    network: NetworkPolicy,
    env: &mut BTreeMap<String, String>,
) -> io::Result<Command> {
    let program = runtime_path(program)?;
    let executables: BTreeMap<String, String> = serde_json::from_str(helpers)?;
    let entry = Path::new(&program);
    if !executables.contains_key("/bin/sh")
        || (entry.is_absolute() && !entry.starts_with(root) && !executables.contains_key(&program))
    {
        return Err(io::Error::other("missing isolated runtime identity"));
    }
    for (path, expected) in &executables {
        let actual = match path.strip_suffix('/') {
            Some(directory) => tree_sha256_hex(root, Path::new(directory))?,
            None => crate::file_sha256_hex(Path::new(path))?,
        };
        if !Path::new(path).is_absolute() || actual != *expected {
            return Err(io::Error::other(format!(
                "tool runtime digest mismatch: {path}"
            )));
        }
    }
    let mut command = platform(root, executables.keys(), network, env)?;
    // Wrap the sandbox before attaching descriptors to the process we spawn.
    if let Some((guard, prefix)) = guard.split_first() {
        let sandbox = command.into_std();
        command = Command::new(guard);
        command
            .args(prefix)
            .arg(sandbox.get_program())
            .args(sandbox.get_args());
    }
    if env
        .get("PATH")
        .is_some_and(|path| Path::new(path).starts_with(root))
    {
        #[cfg(target_os = "linux")]
        {
            if !env.contains_key("HOME") {
                command.args([
                    "--dir",
                    "/private-home",
                    "--setenv",
                    "HOME",
                    "/private-home",
                ]);
            }
            bind_data(
                &mut command,
                "/etc/hosts",
                "127.0.0.1 localhost\n::1 localhost\n",
            )?;
            // A full procfs exposes host information even in a new PID namespace.
            // Supply the 52-field stat record with unavailable counters zeroed.
            let stat = format!("1 (sandbox) R{}\n", " 0".repeat(49));
            bind_data(&mut command, "/proc/self/stat", &stat)?;
        }
        // macOS denies writes to the system temporary directory outside the action.
        #[cfg(target_os = "macos")]
        env.entry("TMPDIR".into())
            .or_insert_with(|| root.to_string_lossy().into_owned());
    }
    // Apply loader overrides only inside the new mount namespace.
    if cfg!(target_os = "linux") {
        for (key, value) in env.extract_if(.., |key, _| key.starts_with("LD_")) {
            command.args(["--setenv", &key, &value]);
        }
        command.arg("--");
    }
    command.arg(program).args(args);
    Ok(command)
}

#[cfg(target_os = "linux")]
fn bind_data(command: &mut Command, path: &str, contents: &str) -> io::Result<()> {
    use std::io::{Seek, Write};
    use std::os::fd::AsRawFd;

    let mut file = tempfile::tempfile()?;
    file.write_all(contents.as_bytes())?;
    file.rewind()?;
    command.args(["--ro-bind-data", &file.as_raw_fd().to_string(), path]);
    // SAFETY: only fcntl runs after fork, on the descriptor owned by the closure.
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || {
            rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty())?;
            Ok(())
        });
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn platform<'a>(
    root: &Path,
    executables: impl Iterator<Item = &'a String>,
    network: NetworkPolicy,
    _: &BTreeMap<String, String>,
) -> io::Result<Command> {
    let mut command = Command::new("/usr/bin/bwrap");
    command.args(["--die-with-parent", "--unshare-all", "--cap-drop", "ALL"]);
    if !network.is_denied() {
        command.arg("--share-net");
    }
    command.args(["--dev", "/dev", "--tmpfs", "/tmp"]);
    // Library directories also contain executables. Mount only the platform runtime.
    let multiarch = format!("/lib/{}-linux-gnu", std::env::consts::ARCH);
    for dir in ["/lib", "/lib64", &multiarch] {
        if !Path::new(dir).is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if (name.starts_with("ld-") && name.contains(".so"))
                || matches!(
                    name.as_ref(),
                    "libc.so.6"
                        | "libm.so.6"
                        | "libgcc_s.so.1"
                        | "libtinfo.so.6"
                        | "libpthread.so.0"
                        | "librt.so.1"
                        | "libz.so.1"
                        | "libdl.so.2"
                )
            {
                let path = entry.path();
                command.arg("--ro-bind").arg(&path).arg(&path);
            }
        }
    }
    for path in executables {
        let path = path.strip_suffix('/').unwrap_or(path);
        command.args(["--ro-bind", path, path]);
    }
    command.arg("--bind").arg(root).arg(root);
    Ok(command)
}

#[cfg(target_os = "macos")]
fn platform<'a>(
    root: &Path,
    executables: impl Iterator<Item = &'a String>,
    network: NetworkPolicy,
    env: &BTreeMap<String, String>,
) -> io::Result<Command> {
    let mut command = Command::new("/usr/bin/sandbox-exec");
    // Workers can spell the canonical action root through the /var or /tmp symlink.
    let mut profile = String::from(
        r#"
        (version 1) (allow default)
        (deny file-read* file-write* process-exec)
        (allow file-read* file-write* process-exec (subpath (param "ROOT")))
        (allow file-read* (literal "/") (subpath "/usr/lib") (subpath "/System/Library")
            (literal "/var") (literal "/tmp")
            (literal "/private/var/select/sh") (literal "/dev/null"))
        (allow file-write* (literal "/dev/null"))
    "#,
    );
    if network.is_denied() {
        profile.push_str(super::isolation::DENY_NETWORK_RULES);
    }
    let programs = env
        .get("PATH")
        .is_some_and(|path| Path::new(path).starts_with(root));
    let root = root.canonicalize()?;
    command.arg("-D").arg(format!("ROOT={}", root.display()));
    // realpath checks each ancestor, but must not be able to list its contents.
    for (i, parent) in root.ancestors().skip(1).filter(|_| programs).enumerate() {
        command
            .arg("-D")
            .arg(format!("PARENT{i}={}", parent.display()));
        profile.push_str(&format!(
            " (allow file-read-metadata (literal (param \"PARENT{i}\")))"
        ));
    }
    for (i, path) in executables.enumerate() {
        let (path, filter) = match path.strip_suffix('/') {
            Some(directory) => (directory, "subpath"),
            None => (path.as_str(), "literal"),
        };
        command.arg("-D").arg(format!(
            "EXE{i}={}",
            Path::new(path).canonicalize()?.display()
        ));
        profile.push_str(&format!(
            " (allow file-read* process-exec ({filter} (param \"EXE{i}\")))"
        ));
    }
    command.args(["-p", &profile, "--"]);
    Ok(command)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform<'a>(
    _: &Path,
    _: impl Iterator<Item = &'a String>,
    _: NetworkPolicy,
    _: &BTreeMap<String, String>,
) -> io::Result<Command> {
    Err(io::Error::other(
        "local artifact tool isolation requires Linux or macOS",
    ))
}
