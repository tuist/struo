//! Drains a child's piped stdout and stderr into the CAS.

use struo_cas::{CacheProvider, Digest};
use tokio::io::AsyncRead;
use tokio::process::{ChildStderr, ChildStdout};

use super::Capture;
use crate::stream::{self, ActionOutputObserver, Destination};
use crate::Result;

/// Capture a piped stream into the CAS, or resolve to `None` when the
/// stream was redirected to a file (and therefore not piped).
async fn capture_stream<R: AsyncRead + Unpin>(
    cache: &CacheProvider,
    pipe: Option<R>,
) -> Result<Option<Digest>> {
    match pipe {
        Some(pipe) => Ok(Some(cache.put_stream(pipe).await?)),
        None => Ok(None),
    }
}

/// Streaming counterpart of [`capture_stream`]: tee a piped stream to the
/// parent while capturing it, or resolve to `None` when redirected.
async fn capture_stream_streaming<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    destination: Destination,
    cache: &CacheProvider,
) -> Result<Option<Digest>> {
    match pipe {
        Some(pipe) => Ok(Some(
            stream::to_cache(pipe, destination, cache, true).await?,
        )),
        None => Ok(None),
    }
}

async fn capture_stream_observed<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    destination: Destination,
    cache: &CacheProvider,
    stream_to_parent: bool,
    observer: &dyn ActionOutputObserver,
    redactor: Option<&crate::Redactor>,
) -> Result<Option<Digest>> {
    match pipe {
        Some(pipe) => Ok(Some(
            stream::to_cache_with_observer(
                pipe,
                destination,
                cache,
                stream_to_parent,
                Some(observer),
                redactor,
            )
            .await?,
        )),
        None => Ok(None),
    }
}

pub(super) async fn capture_pipes(
    capture: Capture<'_>,
    cache: &CacheProvider,
    stdout_pipe: Option<ChildStdout>,
    stderr_pipe: Option<ChildStderr>,
    redirect: super::Redirect<'_>,
    redactor: Option<&crate::Redactor>,
) -> Result<(Option<Digest>, Option<Digest>)> {
    tokio::try_join!(
        capture_one(
            capture,
            cache,
            stdout_pipe,
            Destination::Stdout,
            redirect.stdout.is_some(),
            redactor,
        ),
        capture_one(
            capture,
            cache,
            stderr_pipe,
            Destination::Stderr,
            redirect.stderr.is_some(),
            redactor,
        ),
    )
}

async fn capture_one<R: AsyncRead + Unpin>(
    capture: Capture<'_>,
    cache: &CacheProvider,
    pipe: Option<R>,
    destination: Destination,
    redirected: bool,
    redactor: Option<&crate::Redactor>,
) -> Result<Option<Digest>> {
    if redirected {
        return capture_stream(cache, pipe).await;
    }
    match capture {
        Capture::Cached => capture_stream(cache, pipe).await,
        Capture::Streaming => capture_stream_streaming(pipe, destination, cache).await,
        Capture::Observed {
            stream_to_parent,
            observer,
        } => {
            capture_stream_observed(
                pipe,
                destination,
                cache,
                stream_to_parent,
                observer,
                redactor,
            )
            .await
        }
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fmt::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    #[tokio::test]
    async fn redirected_streams_preserve_literal_artifact_magic_bytes() {
        let root = tempfile::tempdir().unwrap();
        let cache = CacheProvider::Local(struo_cas::Cas::open(root.path().join("cache")));
        let destination = crate::WorkspacePath::try_from(".struo/out/metadata").unwrap();
        for magic in [
            &b""[..],
            &b"hello"[..],
            &b"struo.file.v1\0"[..],
            &b"struo.directory.v2\0"[..],
            &b"struo.directory.a1\0"[..],
            &b"struo.remote-output.v1\0"[..],
        ] {
            let mut bytes = magic.to_vec();
            if magic.starts_with(b"struo.") {
                bytes.extend_from_slice(&0o755_u32.to_le_bytes());
                bytes.extend_from_slice(b"payload\x00\xFF");
            }
            let mut escaped = String::new();
            for byte in &bytes {
                write!(escaped, "\\{byte:03o}").unwrap();
            }
            let mut child = tokio::process::Command::new("/bin/sh")
                .args(["-c", &format!("printf '{escaped}'; printf '{escaped}' >&2")])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let (stdout, stderr) = capture_pipes(
                Capture::Cached,
                &cache,
                child.stdout.take(),
                child.stderr.take(),
                super::super::Redirect {
                    stdout: Some(&destination),
                    stderr: Some(&destination),
                },
                None,
            )
            .await
            .unwrap();
            assert!(child.wait().await.unwrap().success());
            for digest in [stdout, stderr] {
                let result = struo_cas::ActionResult {
                    exit_code: 0,
                    stdout: None,
                    stderr: None,
                    outputs: BTreeMap::from([(destination.to_string(), digest.unwrap())]),
                };
                crate::outputs::restore_streams(&result, root.path(), &cache)
                    .await
                    .unwrap();
                assert_eq!(
                    std::fs::read(destination.resolve(root.path())).unwrap(),
                    bytes
                );
                assert_eq!(
                    std::fs::metadata(destination.resolve(root.path()))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600
                );
                std::fs::remove_file(destination.resolve(root.path())).unwrap();
            }
        }
    }
}
