use std::collections::BTreeMap;
use std::path::Path;
use std::process::Output;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::local::{spawn, supervise};
use crate::{Error, NetworkPolicy, Result};

/// Capture an original-path probe with private scratch, denied network and no
/// writable host paths. The executable must dispatch `maybe_run_read_only_helper`.
pub async fn capture_read_only_command(
    argv: &[String],
    env: &BTreeMap<String, String>,
    workspace: &Path,
    cwd: &Path,
    timeout_ms: u64,
    max_output_bytes: u64,
    allow_network_bind: bool,
) -> Result<Output> {
    let (program, arguments) = argv.split_first().ok_or(Error::EmptyArgv)?;
    let spawn_error = |source| Error::Spawn {
        program: program.clone(),
        source,
    };
    if timeout_ms == 0 {
        return Err(spawn_error(std::io::Error::other(
            "read-only probe requires an absolute cwd and positive timeout",
        )));
    }
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let scratch = builder.tempdir().map_err(spawn_error)?;
    let scratch_path = scratch.path().canonicalize().map_err(spawn_error)?;
    let scratch_text = scratch_path
        .to_str()
        .ok_or_else(|| spawn_error(std::io::Error::other("scratch path must be UTF-8")))?;
    let mut env = env.clone();
    for name in ["TMPDIR", "TMP", "TEMP"] {
        env.insert(name.into(), scratch_text.into());
    }
    env.entry("HOME".into())
        .or_insert_with(|| scratch_text.into());
    let reads = crate::access_trace::tracked::start(&scratch_path).map_err(spawn_error)?;
    let mut command = super::command(
        program,
        arguments,
        workspace,
        &scratch_path,
        NetworkPolicy::Deny,
        &env,
        allow_network_bind,
        reads.as_ref(),
    )?;
    let resolved_cwd = super::private_cwd(cwd, &scratch_path).map_err(spawn_error)?;
    if !resolved_cwd.is_absolute() {
        return Err(spawn_error(std::io::Error::other(
            "read-only probe requires an absolute or private cwd",
        )));
    }
    if resolved_cwd.starts_with(&scratch_path) {
        std::fs::create_dir_all(&resolved_cwd).map_err(spawn_error)?;
    }
    command.current_dir(resolved_cwd);
    let mut group = spawn(
        &mut command,
        NetworkPolicy::Deny,
        None,
        None,
        workspace,
        None,
        None,
    )
    .map_err(spawn_error)?;
    let stdout = group
        .take_stdout()
        .expect("read-only command uses piped stdout");
    let stderr = group
        .take_stderr()
        .expect("read-only command uses piped stderr");
    let capture = async {
        tokio::try_join!(
            read(stdout, max_output_bytes),
            read(stderr, max_output_bytes)
        )
    };
    let (status, (stdout, stderr)) =
        supervise::supervise(group, program, Some(timeout_ms), capture).await?;
    crate::access_trace::tracked::complete(reads, &scratch_path);
    drop(scratch);
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

async fn read(mut pipe: impl AsyncRead + Unpin, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; 8192];
    loop {
        let count = pipe.read(&mut buffer).await.map_err(|source| Error::Wait {
            program: "read-only probe".into(),
            source,
        })?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len() as u64 + count as u64 > limit {
            return Err(Error::ExecutorResourceLimit {
                executor: "local".into(),
                resource: "captured output bytes",
                limit,
            });
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}
