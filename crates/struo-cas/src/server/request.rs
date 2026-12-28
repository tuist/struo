use std::io;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::timeout;

use super::protocol::{reply, reply_with_headers, Method, Request};
use super::{storage, Storage, TransferBudget, CHUNK, IDLE};

pub(super) async fn serve(
    socket: &mut TcpStream,
    storage: &Mutex<Storage>,
    request: Request,
    input: &[u8],
    budget: &TransferBudget,
) -> io::Result<()> {
    let Request {
        method,
        key,
        head_keys,
        length,
        expect,
        keep_alive,
        zstd,
    } = request;
    let staging = if matches!(method, Method::Put | Method::Create) {
        let Ok(Ok(reservation)) =
            timeout(IDLE, budget.reserve_staging(storage::charge(length))).await
        else {
            reply(socket, 507, 0, false).await?;
            return Err(io::Error::other("upload staging budget exhausted"));
        };
        Some(reservation)
    } else {
        None
    };
    // Serializing disk transfers also pins every active reader against eviction
    // and keeps replacement accounting atomic across cancellation.
    let Ok(mut storage) = timeout(IDLE, storage.lock()).await else {
        reply(socket, 503, 0, false).await?;
        return Err(io::Error::other("cache storage busy"));
    };
    if let Some(keys) = head_keys {
        let mut sizes = Vec::with_capacity(keys.len());
        for key in keys {
            sizes.push(match storage.reader(&key).await? {
                Some((_, size)) => size.to_string(),
                None => "-".to_owned(),
            });
        }
        let headers = format!("X-Struo-Head-Sizes: {}\r\n", sizes.join(","));
        return reply_with_headers(socket, 200, 0, keep_alive, &headers).await;
    }
    if let Some(staging) = staging {
        if method == Method::Create && storage.reader(&key).await?.is_some() {
            drop(storage);
            // Drain the losing upload so a reset cannot hide the winner's response.
            receive(socket, input, length, expect, &mut tokio::io::sink()).await?;
            return reply(socket, 412, 0, keep_alive).await;
        }
        if !storage.prepare(&key, length).await? {
            reply(socket, 507, 0, false).await?;
            return Err(io::Error::other("cache capacity exhausted"));
        }
        let temporary = tempfile::Builder::new()
            .prefix(".upload-")
            .tempfile_in(&storage.directory)?;
        let mut destination = tokio::fs::File::from_std(temporary.reopen()?);
        receive(socket, input, length, expect, &mut destination).await?;
        storage.touch(temporary.as_file())?;
        destination.sync_all().await?;
        drop(destination);
        storage.publish(temporary, &key, length)?;
        drop(staging);
        reply(socket, 204, 0, keep_alive).await
    } else {
        let headers = if method == Method::Get && key.starts_with("v1.ac.") {
            "X-Struo-Create: 1\r\n"
        } else {
            ""
        };
        let Some((source, length)) = storage.reader(&key).await? else {
            return reply_with_headers(socket, 404, 0, keep_alive, headers).await;
        };
        if method == Method::Get {
            super::download::send(
                socket,
                source,
                length,
                headers,
                zstd && key.starts_with("v1.cas."),
                keep_alive,
                budget,
            )
            .await
        } else {
            reply(socket, 200, length, keep_alive).await
        }
    }
}

async fn receive(
    socket: &mut TcpStream,
    input: &[u8],
    length: u64,
    expect: bool,
    destination: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> io::Result<()> {
    if expect {
        timeout(IDLE, socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")).await??;
    }
    let buffered = input
        .len()
        .min(usize::try_from(length).unwrap_or(usize::MAX));
    destination.write_all(&input[..buffered]).await?;
    let mut remaining = length - buffered as u64;
    let mut buffer = vec![0; CHUNK];
    while remaining != 0 {
        let count = usize::try_from(remaining).unwrap_or(usize::MAX).min(CHUNK);
        let read = match timeout(IDLE, socket.read(&mut buffer[..count])).await {
            Ok(Ok(read)) if read != 0 => read,
            _ => {
                reply(socket, 400, 0, false).await?;
                return Err(io::Error::other("incomplete upload"));
            }
        };
        destination.write_all(&buffer[..read]).await?;
        remaining -= read as u64;
    }
    destination.flush().await
}
