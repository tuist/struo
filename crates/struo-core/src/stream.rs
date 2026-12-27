use std::sync::Arc;

use struo_cas::{CacheProvider, Digest};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Error, Result};

/// The stream that produced a chunk of action output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionOutputStream {
    Stdout,
    Stderr,
}

/// Receives output as an action produces it.
///
/// Observers are called from the task draining an action's output pipe. They
/// must return promptly and must not retain unbounded output in memory.
pub trait ActionOutputObserver: Send + Sync {
    fn observe(&self, stream: ActionOutputStream, bytes: &[u8]);

    /// An observer for the actions of `target_id`, for observers that report
    /// which target produced their output. `None` keeps using this one.
    fn for_target(&self, _target_id: &str) -> Option<Arc<dyn ActionOutputObserver>> {
        None
    }

    /// The value of declared secret `name` for this action, asked for only
    /// when the executor starts the action's process, so a cache hit asks
    /// for nothing. The observer knows which action it watches, so it is
    /// the one that requests and records the grant. Observers that don't
    /// grant secrets refuse.
    fn grant_secret<'a>(&'a self, name: &'a str) -> SecretGrant<'a> {
        Box::pin(async move {
            Err(format!(
                "this run can't hand secret `{name}` to an action; run it as a graph target"
            ))
        })
    }
}

/// A pending secret grant. The error names the secret, never a value.
pub type SecretGrant<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = std::result::Result<crate::SecretValue, String>>
            + Send
            + 'a,
    >,
>;

/// Bounded pipe size for connecting producers to CAS streaming writes.
/// This keeps subprocess output memory bounded while letting the CAS
/// reader apply backpressure.
pub const PIPE_CAPACITY: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub enum Destination {
    Stdout,
    Stderr,
}

impl From<Destination> for ActionOutputStream {
    fn from(value: Destination) -> Self {
        match value {
            Destination::Stdout => Self::Stdout,
            Destination::Stderr => Self::Stderr,
        }
    }
}

/// Forwards a stream to the CAS and optionally mirrors it to stdout or
/// stderr. Parent write failures fail the whole operation; any scratch
/// data left by a cancelled CAS write is ignored by future cache reads.
pub async fn to_cache<R>(
    reader: R,
    destination: Destination,
    cache: &CacheProvider,
    stream_to_parent: bool,
) -> Result<Digest>
where
    R: AsyncRead + Unpin,
{
    to_cache_with_observer(reader, destination, cache, stream_to_parent, None, None).await
}

/// Forwards a stream to the CAS, optionally mirrors it to the parent, and
/// reports each received chunk to an observer.
pub async fn to_cache_with_observer<R>(
    mut reader: R,
    destination: Destination,
    cache: &CacheProvider,
    stream_to_parent: bool,
    observer: Option<&dyn ActionOutputObserver>,
    redactor: Option<&crate::Redactor>,
) -> Result<Digest>
where
    R: AsyncRead + Unpin,
{
    let mut redacting = redactor.map(crate::secrets::StreamRedactor::new);
    let mut pass_on = |bytes: &[u8], last: bool| -> Vec<u8> {
        match redacting.as_mut() {
            Some(stream) => {
                let mut out = stream.push(bytes);
                if last {
                    out.extend(redacting.take().expect("redacting stream").finish());
                }
                out
            }
            None => bytes.to_vec(),
        }
    };
    let mut buf = [0_u8; 4 * 1024];
    let mut n = reader.read(&mut buf).await.map_err(|source| Error::Wait {
        program: "stream".to_string(),
        source,
    })?;
    if n == 0 {
        return cache
            .put_stream(tokio::io::empty())
            .await
            .map_err(Error::from);
    }
    let (mut pipe_reader, mut pipe_writer) = tokio::io::duplex(PIPE_CAPACITY);
    let forward = async {
        loop {
            let last = n == 0;
            let bytes = pass_on(&buf[..n], last);
            if !bytes.is_empty() {
                write_parent(&bytes, destination, stream_to_parent).await?;
                if let Some(observer) = observer {
                    observer.observe(destination.into(), &bytes);
                }
                write_pipe(&mut pipe_writer, &bytes).await?;
            }
            if last {
                break;
            }
            n = reader.read(&mut buf).await.map_err(|source| Error::Wait {
                program: "stream".to_string(),
                source,
            })?;
        }
        shutdown_pipe(&mut pipe_writer).await
    };
    let store = async {
        cache
            .put_stream(&mut pipe_reader)
            .await
            .map_err(Error::from)
    };
    let ((), digest) = tokio::try_join!(forward, store)?;
    Ok(digest)
}

/// Writes bytes to the caller's terminal stream when live mirroring is
/// enabled.
pub async fn write_parent(
    bytes: &[u8],
    destination: Destination,
    stream_to_parent: bool,
) -> Result<()> {
    if !stream_to_parent {
        return Ok(());
    }
    match destination {
        Destination::Stdout => {
            let mut out = tokio::io::stdout();
            out.write_all(bytes).await.map_err(|source| Error::Wait {
                program: "stdout".to_string(),
                source,
            })?;
            out.flush().await.map_err(|source| Error::Wait {
                program: "stdout".to_string(),
                source,
            })?;
        }
        Destination::Stderr => {
            let mut err = tokio::io::stderr();
            err.write_all(bytes).await.map_err(|source| Error::Wait {
                program: "stderr".to_string(),
                source,
            })?;
            err.flush().await.map_err(|source| Error::Wait {
                program: "stderr".to_string(),
                source,
            })?;
        }
    }
    Ok(())
}

/// Writes a complete chunk into the bounded CAS pipe.
pub async fn write_pipe<W>(writer: &mut W, bytes: &[u8]) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    writer.write_all(bytes).await.map_err(|source| Error::Wait {
        program: "stream".to_string(),
        source,
    })
}

/// Flushes and closes the bounded CAS pipe so the reader observes EOF.
pub async fn shutdown_pipe<W>(writer: &mut W) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    writer.flush().await.map_err(|source| Error::Wait {
        program: "stream".to_string(),
        source,
    })?;
    writer.shutdown().await.map_err(|source| Error::Wait {
        program: "stream".to_string(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use struo_cas::{CacheProvider, Cas};
    use tempfile::TempDir;

    fn fresh_cas() -> (TempDir, Cas) {
        let tmp = TempDir::new().unwrap();
        let cas = Cas::open(tmp.path());
        (tmp, cas)
    }

    #[tokio::test]
    async fn stream_to_cache_handles_payload_larger_than_pipe_capacity() {
        let (_tmp, cas) = fresh_cas();
        let cache = CacheProvider::Local(cas.clone());
        let payload = vec![b'x'; PIPE_CAPACITY * 2 + 123];

        let digest = to_cache(
            std::io::Cursor::new(payload.clone()),
            Destination::Stdout,
            &cache,
            false,
        )
        .await
        .unwrap();

        assert_eq!(cas.get_blob(&digest).await.unwrap(), payload);
    }

    #[tokio::test]
    async fn observed_capture_preserves_delayed_output_and_empty_streams() {
        #[derive(Default)]
        struct Output(std::sync::Mutex<Vec<u8>>);
        impl ActionOutputObserver for Output {
            fn observe(&self, stream: ActionOutputStream, bytes: &[u8]) {
                assert!(matches!(stream, ActionOutputStream::Stderr));
                self.0.lock().unwrap().extend_from_slice(bytes);
            }
        }

        let (_tmp, cas) = fresh_cas();
        let cache = CacheProvider::Local(cas.clone());
        for size in [0, 1, 4095, 4096, 4097, PIPE_CAPACITY * 2 + 123] {
            let payload = (0..size)
                .map(|i| u8::try_from(i % 251).unwrap())
                .collect::<Vec<_>>();
            let output = Output::default();
            let (mut writer, reader) = tokio::io::duplex(17);
            let send = async {
                tokio::task::yield_now().await;
                writer.write_all(&payload).await.unwrap();
                writer.shutdown().await.unwrap();
            };
            let capture = to_cache_with_observer(
                reader,
                Destination::Stderr,
                &cache,
                false,
                Some(&output),
                None,
            );
            let (digest, ()) = tokio::join!(capture, send);
            let digest = digest.unwrap();
            assert_eq!(digest, Digest::of_bytes(&payload));
            assert_eq!(cas.get_blob(&digest).await.unwrap(), payload);
            assert_eq!(*output.0.lock().unwrap(), payload);
        }
    }
}
