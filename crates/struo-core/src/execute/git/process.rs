use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::local::process_group::GroupChild;
use crate::{ExecutionPermit, RemoteIoLimits, Result};

use super::invalid;

#[path = "references.rs"]
mod references;

pub(super) struct BatchItem<'a> {
    pub(super) oid: &'a str,
    pub(super) output: Option<PathBuf>,
    pub(super) size: u64,
    pub(super) executable: bool,
}

pub(super) struct Git {
    scratch: Arc<tempfile::TempDir>,
    limits: RemoteIoLimits,
    cancellation: CancellationToken,
    lease: Option<ExecutionPermit>,
    deadline: tokio::time::Instant,
}

impl Git {
    pub(super) fn new(
        scratch: Arc<tempfile::TempDir>,
        limits: RemoteIoLimits,
        cancellation: CancellationToken,
        lease: Option<ExecutionPermit>,
    ) -> Self {
        Self {
            scratch,
            limits,
            cancellation,
            lease,
            deadline: tokio::time::Instant::now() + limits.artifact_download_timeout,
        }
    }

    pub(super) async fn cat_file_batch(
        &self,
        repository: &Path,
        items: &[BatchItem<'_>],
    ) -> Result<Vec<(usize, Vec<u8>)>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if self.cancellation.is_cancelled() {
            return Err(invalid("acquisition cancelled"));
        }
        let mut command = self.command(repository);
        command
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = GroupChild::spawn(&mut command).map_err(|_| invalid("cannot start Git"))?;
        let stdin = child
            .take_stdin()
            .ok_or_else(|| invalid("missing Git stdin"))?;
        let stdout = child
            .take_stdout()
            .ok_or_else(|| invalid("missing Git stdout"))?;
        let stderr = child
            .take_stderr()
            .ok_or_else(|| invalid("missing Git stderr"))?;
        let mut discard = tokio::io::sink();
        let writer = write_batch_request(stdin, items);
        let reader = read_batch_records(stdout, items);
        let streams = async {
            let ((), symlinks, _) = tokio::try_join!(
                writer,
                reader,
                copy_bounded(stderr, &mut discard, self.limits.control_bytes())
            )?;
            Ok(symlinks)
        };
        let outcome = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => Err(invalid("acquisition cancelled")),
            () = tokio::time::sleep_until(self.deadline) => Err(invalid("acquisition deadline exceeded")),
            result = self.monitor() => result.and(Err(invalid("staging monitor stopped"))),
            result = streams => result,
        };
        if outcome.is_err() {
            child.kill_group();
        }
        let status = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => {
                child.kill_group();
                child.reap().await
            },
            () = tokio::time::sleep_until(self.deadline) => {
                child.kill_group();
                child.reap().await
            },
            status = child.reap() => status,
        }
        .map_err(|_| invalid("cannot reap Git"))?;
        let symlinks = outcome?;
        if !status.success() {
            return Err(invalid(
                "Git acquisition command failed; check repository access and the exact commit",
            ));
        }
        self.check_staging().await?;
        Ok(symlinks)
    }

    pub(super) async fn capture(
        &self,
        repository: &Path,
        args: &[&str],
        limit: u64,
    ) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.run(repository, args, &mut bytes, limit).await?;
        Ok(bytes)
    }

    async fn run<W: AsyncWrite + Unpin>(
        &self,
        repository: &Path,
        args: &[&str],
        output: &mut W,
        limit: u64,
    ) -> Result<u64> {
        if self.cancellation.is_cancelled() {
            return Err(invalid("acquisition cancelled"));
        }
        tracing::trace!(
            operation = args.first().copied().unwrap_or_default(),
            "running Git acquisition operation"
        );
        let mut command = self.command(repository);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.run_command(command, output, limit).await
    }

    async fn run_command<W: AsyncWrite + Unpin>(
        &self,
        mut command: Command,
        output: &mut W,
        limit: u64,
    ) -> Result<u64> {
        let mut child = GroupChild::spawn(&mut command).map_err(|_| invalid("cannot start Git"))?;
        let stdout = child
            .take_stdout()
            .ok_or_else(|| invalid("missing Git stdout"))?;
        let stderr = child
            .take_stderr()
            .ok_or_else(|| invalid("missing Git stderr"))?;
        let mut discard = tokio::io::sink();
        let streams = async {
            tokio::try_join!(
                copy_bounded(stdout, output, limit),
                copy_bounded(stderr, &mut discard, self.limits.control_bytes())
            )
            .map(|(bytes, _)| bytes)
        };
        let outcome = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => Err(invalid("acquisition cancelled")),
            () = tokio::time::sleep_until(self.deadline) => Err(invalid("acquisition deadline exceeded")),
            result = self.monitor() => result.and(Err(invalid("staging monitor stopped"))),
            result = streams => result,
        };
        if outcome.is_err() {
            child.kill_group();
        }
        let status = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => {
                child.kill_group();
                child.reap().await
            },
            () = tokio::time::sleep_until(self.deadline) => {
                child.kill_group();
                child.reap().await
            },
            status = child.reap() => status,
        }
        .map_err(|_| invalid("cannot reap Git"))?;
        let bytes = outcome?;
        if !status.success() {
            return Err(invalid(
                "Git acquisition command failed; check repository access and the exact commit",
            ));
        }
        self.check_staging().await?;
        Ok(bytes)
    }

    fn command(&self, repository: &Path) -> Command {
        let mut command = Command::new("git");
        command.env_clear();
        for key in ["PATH", "SystemRoot", "SYSTEMROOT"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        command
            .current_dir(repository)
            .env("HOME", self.scratch.path())
            .env("USERPROFILE", self.scratch.path())
            .env("XDG_CONFIG_HOME", self.scratch.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("LC_ALL", "C")
            .args([
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
                "-c",
                "protocol.file.allow=always",
                "-c",
                "credential.helper=",
                "-c",
                "http.extraHeader=",
                "-c",
                "http.followRedirects=false",
                "-c",
                "http.sslVerify=true",
                "-c",
                "core.hooksPath=",
                "-c",
                "fetch.fsckObjects=true",
                "-c",
                "transfer.fsckObjects=true",
                "-c",
                "fetch.recurseSubmodules=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
            ]);
        command
    }

    async fn monitor(&self) -> Result<()> {
        loop {
            self.check_staging().await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn check_staging(&self) -> Result<()> {
        let scratch = Arc::clone(&self.scratch);
        let limits = self.limits;
        super::super::spawn_admitted(self.lease.as_ref(), move || {
            staged_size(scratch.path(), limits)
        })
        .await
        .map_err(|_| invalid("staging monitor task failed"))?
    }
}

async fn copy_bounded<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut input: R,
    output: &mut W,
    limit: u64,
) -> Result<u64> {
    let mut bytes = 0_u64;
    let mut buffer = vec![0_u8; 16 * 1024];
    loop {
        let read = input
            .read(&mut buffer)
            .await
            .map_err(|_| invalid("cannot read Git stream"))?;
        if read == 0 {
            return Ok(bytes);
        }
        bytes = bytes.saturating_add(read as u64);
        if bytes > limit {
            return Err(invalid("Git stream byte limit exceeded"));
        }
        output
            .write_all(&buffer[..read])
            .await
            .map_err(|_| invalid("cannot write Git stream"))?;
    }
}

fn staged_size(root: &Path, limits: RemoteIoLimits) -> Result<()> {
    let mut directories = vec![root.to_path_buf()];
    let mut bytes = 0_u64;
    let mut entries = 0_usize;
    let mut metadata_bytes = 0_u64;
    while let Some(directory) = directories.pop() {
        let children = match std::fs::read_dir(directory) {
            Ok(children) => children,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(invalid("cannot inspect Git staging")),
        };
        for child in children {
            let child = child.map_err(|_| invalid("cannot inspect Git staging entry"))?;
            let metadata = match std::fs::symlink_metadata(child.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(invalid("cannot inspect Git staging entry")),
            };
            entries = entries.saturating_add(1);
            bytes = bytes.saturating_add(metadata.len());
            if entries > limits.max_archive_entries || bytes > limits.max_staging_bytes {
                return Err(invalid("Git staging byte or entry limit exceeded"));
            }
            if metadata.is_dir() {
                metadata_bytes = metadata_bytes
                    .saturating_add(child.path().as_os_str().as_encoded_bytes().len() as u64);
                if metadata_bytes > limits.max_metadata_bytes / 4 {
                    return Err(invalid("Git staging directory metadata limit exceeded"));
                }
                directories.push(child.path());
            }
        }
    }
    Ok(())
}

async fn write_batch_request<W: AsyncWrite + Unpin>(
    mut stdin: W,
    items: &[BatchItem<'_>],
) -> Result<()> {
    let mut request = Vec::with_capacity(items.len().saturating_mul(42).min(64 * 1024));
    for item in items {
        request.extend_from_slice(item.oid.as_bytes());
        request.push(b'\n');
        if request.len() >= 32 * 1024 {
            stdin
                .write_all(&request)
                .await
                .map_err(|_| invalid("cannot write Git batch request"))?;
            request.clear();
        }
    }
    if !request.is_empty() {
        stdin
            .write_all(&request)
            .await
            .map_err(|_| invalid("cannot write Git batch request"))?;
    }
    stdin
        .shutdown()
        .await
        .map_err(|_| invalid("cannot close Git batch request"))?;
    drop(stdin);
    Ok(())
}

async fn read_batch_records<R: AsyncRead + Unpin>(
    stdout: R,
    items: &[BatchItem<'_>],
) -> Result<Vec<(usize, Vec<u8>)>> {
    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let mut line = String::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut symlinks = Vec::new();
    for (index, item) in items.iter().enumerate() {
        line.clear();
        let header_bytes = reader
            .read_line(&mut line)
            .await
            .map_err(|_| invalid("cannot read Git batch header"))?;
        if header_bytes == 0 || line.len() > 256 {
            return Err(invalid("invalid Git batch header"));
        }
        let header = line.trim_end_matches('\n');
        let mut parts = header.split(' ');
        let actual_oid = parts.next();
        let actual_kind = parts.next();
        let actual_size = parts.next().and_then(|value| value.parse::<u64>().ok());
        if actual_oid != Some(item.oid)
            || actual_kind != Some("blob")
            || actual_size != Some(item.size)
            || parts.next().is_some()
        {
            return Err(invalid("source blob length did not match its tree entry"));
        }
        if let Some(output) = &item.output {
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
                .await
                .map_err(|_| invalid("cannot create source blob"))?;
            let mut remaining = item.size;
            while remaining > 0 {
                let chunk =
                    usize::try_from(remaining.min(buffer.len() as u64)).unwrap_or(buffer.len());
                let read = reader
                    .read(&mut buffer[..chunk])
                    .await
                    .map_err(|_| invalid("cannot read Git blob stream"))?;
                if read == 0 {
                    return Err(invalid("truncated Git blob stream"));
                }
                file.write_all(&buffer[..read])
                    .await
                    .map_err(|_| invalid("cannot write source blob"))?;
                remaining -= read as u64;
            }
            file.flush()
                .await
                .map_err(|_| invalid("cannot flush source blob"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = if item.executable { 0o755 } else { 0o644 };
                tokio::fs::set_permissions(output, std::fs::Permissions::from_mode(mode))
                    .await
                    .map_err(|_| invalid("cannot set source executable bit"))?;
            }
            #[cfg(not(unix))]
            if item.executable {
                return Err(invalid(
                    "executable source modes are unsupported on this host",
                ));
            }
        } else {
            if item.size > 4096 {
                return Err(invalid("symbolic link target exceeds limit"));
            }
            let mut target = vec![0_u8; usize::try_from(item.size).unwrap_or(4096)];
            reader
                .read_exact(&mut target)
                .await
                .map_err(|_| invalid("symbolic link length mismatch"))?;
            symlinks.push((index, target));
        }
        let mut trailer = [0_u8; 1];
        reader
            .read_exact(&mut trailer)
            .await
            .map_err(|_| invalid("missing Git batch record terminator"))?;
        if trailer[0] != b'\n' {
            return Err(invalid("invalid Git batch record terminator"));
        }
    }
    Ok(symlinks)
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;
