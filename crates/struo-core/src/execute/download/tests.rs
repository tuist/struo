use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    Error, ExecutionPermit, Executor, ExecutorResources, ExtractFormat, Integrity, RemoteIoLimits,
    ResourceLimits, ResourcePool, ResourceRequest, WorkspacePath,
};

const SHA256: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[tokio::test]
async fn tar_gzip_members_preserve_all_files() {
    use std::io::Write as _;

    let mut archive = tar::Builder::new(Vec::new());
    for (path, contents) in [("one", "first"), ("two", "second")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, path, contents.as_bytes())
            .unwrap();
    }
    let archive = archive.into_inner().unwrap();
    let mut body = Vec::new();
    for bytes in [&archive[..1024], &archive[1024..]] {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(bytes).unwrap();
        body.extend(encoder.finish().unwrap());
    }
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    let workspace = tempfile::tempdir().unwrap();
    let lease = lease(RemoteIoLimits::default()).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::TarGz),
        0,
        &lease,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("vendor/out/one")).unwrap(),
        "first"
    );
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("vendor/out/two")).unwrap(),
        "second"
    );
}

#[tokio::test]
async fn tar_mixed_ustar_version_checks_the_full_gnu_name() {
    let name = format!("nested/{}", "a".repeat(105));
    for path in [&name, &format!("{name}/../../../../outside")] {
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.as_ustar_mut().unwrap().version = *b"0 ";
        header.set_size(path.len() as u64);
        header.set_entry_type(tar::EntryType::GNULongName);
        archive
            .append_data(&mut header, "@LongLink", path.as_bytes())
            .unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_size(2);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, "short", &b"ok"[..])
            .unwrap();
        let body = archive.into_inner().unwrap();
        let integrity = sha256_integrity(&body);
        let url = serve_archive(body).await;
        let workspace = tempfile::tempdir().unwrap();
        let lease = lease(RemoteIoLimits::default()).await;
        let result = fetch(
            workspace.path(),
            &[url],
            &integrity,
            Some(ExtractFormat::Tar),
            0,
            &lease,
        )
        .await;
        if path == &name {
            result.unwrap();
            assert_eq!(
                std::fs::read(workspace.path().join("vendor/out").join(path)).unwrap(),
                b"ok"
            );
        } else {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("escapes the destination"));
        }
    }
}

#[test]
fn tar_mixed_long_name_rejects_conflicting_extensions() {
    for (pax_size, names) in [
        (true, &[true][..]),
        (false, &[true, false]),
        (false, &[false, true]),
    ] {
        let mut archive = tar::Builder::new(Vec::new());
        if pax_size {
            archive
                .append_pax_extensions([("size", &b"2"[..])])
                .unwrap();
        }
        for mixed in names {
            let mut header = if *mixed {
                let mut header = tar::Header::new_ustar();
                header.as_ustar_mut().unwrap().version = *b"0 ";
                header
            } else {
                tar::Header::new_gnu()
            };
            header.set_entry_type(tar::EntryType::GNULongName);
            header.set_size(5);
            archive
                .append_data(&mut header, "@LongLink", &b"first"[..])
                .unwrap();
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, "short", &b"a"[..])
            .unwrap();
        let body = archive.into_inner().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("input.tar");
        std::fs::write(&path, body).unwrap();
        let error = super::extract_tar_archive(
            &path,
            ExtractFormat::Tar,
            &workspace.path().join("out"),
            0,
            RemoteIoLimits::default(),
            1024,
        )
        .unwrap_err();
        assert!(error.to_string().contains("long name"), "{error}");
    }
}

#[tokio::test]
async fn tar_long_names_are_bounded_before_diagnostic_expansion() {
    for kind in [
        tar::EntryType::GNULongName,
        tar::EntryType::GNULongLink,
        tar::EntryType::XHeader,
    ] {
        for key in ["path", "linkpath"] {
            let mut archive = tar::Builder::new(Vec::new());
            let name = vec![0xff; 4097];
            if kind == tar::EntryType::XHeader {
                archive
                    .append_pax_extensions([(key, name.as_slice())])
                    .unwrap();
            } else {
                let mut header = tar::Header::new_gnu();
                header.set_size(name.len() as u64);
                header.set_entry_type(kind);
                archive
                    .append_data(&mut header, "././@LongLink", &name[..])
                    .unwrap();
            }
            let mut header = tar::Header::new_gnu();
            header.set_size(0);
            archive.append_data(&mut header, "x", &b""[..]).unwrap();
            let body = archive.into_inner().unwrap();
            let integrity = sha256_integrity(&body);
            let url = serve_archive(body).await;
            let workspace = tempfile::tempdir().unwrap();
            let lease = lease(RemoteIoLimits::default()).await;
            let error = fetch(
                workspace.path(),
                &[url],
                &integrity,
                Some(ExtractFormat::Tar),
                0,
                &lease,
            )
            .await
            .unwrap_err();
            assert!(
                error.to_string().contains("path metadata"),
                "{kind:?} {key}: {error}"
            );
            assert!(!workspace.path().join("vendor/out").exists());
        }
    }
}

#[tokio::test]
async fn redirects_do_not_disclose_signed_url_queries() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let received = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        socket
            .write_all(format!("HTTP/1.1 302 Found\r\nlocation: http://{address}/final\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes())
            .await
            .unwrap();
        drop(socket);
        let (mut socket, _) = listener.accept().await.unwrap();
        let count = socket.read(&mut request).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8_lossy(&request[..count]).into_owned()
    });
    let workspace = tempfile::tempdir().unwrap();
    let lease = lease(RemoteIoLimits::default()).await;
    fetch(
        workspace.path(),
        &[format!("http://{address}/signed?token=private")],
        &sha256_integrity(b""),
        None,
        0,
        &lease,
    )
    .await
    .unwrap();
    let request = received.await.unwrap().to_ascii_lowercase();
    assert!(!request.contains("referer:"), "{request}");
    assert!(!request.contains("private"), "{request}");
}

/// Serve one response: `head` (status line and headers), then `body`, then
/// hold the connection open until the client goes away.
async fn serve_once(head: &'static str, body: &'static [u8]) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await;
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        let _ = socket.read(&mut request).await;
    });
    format!("http://{address}/archive.zip")
}

async fn lease(limits: RemoteIoLimits) -> ExecutionPermit {
    ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 1 << 30))))
        .with_remote_io_limits(limits)
        .acquire(Executor::Local, &ResourceRequest::default())
        .await
}

async fn download(url: &str, lease: &ExecutionPermit) -> crate::Result<()> {
    let workspace = tempfile::tempdir().unwrap();
    download_into(workspace.path(), url, SHA256, lease).await
}

#[cfg(unix)]
#[tokio::test]
async fn local_zip_refuses_symlinked_destination_ancestors_without_creating_directories() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("input.zip"), b"not needed").unwrap();
    std::os::unix::fs::symlink(outside.path(), workspace.path().join("alias")).unwrap();
    let error = super::extract_local_zip(
        &WorkspacePath::try_from("input.zip").unwrap(),
        &WorkspacePath::try_from("alias/new/out").unwrap(),
        workspace.path(),
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        Error::FileAction {
            action: "extract_zip",
            ..
        }
    ));
    assert!(!outside.path().join("new").exists());
}

#[tokio::test]
async fn a_declared_length_over_the_limit_is_refused_before_reading() {
    let url = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n", b"").await;
    let lease = lease(RemoteIoLimits {
        max_archive_bytes: 16,
        ..RemoteIoLimits::default()
    })
    .await;
    let error = download(&url, &lease).await.unwrap_err();
    assert!(
        matches!(
            error,
            Error::ExecutorResourceLimit {
                resource: "download bytes",
                limit: 16,
                ..
            }
        ),
        "{error}"
    );
}

#[tokio::test]
async fn an_undeclared_body_over_the_limit_stops_the_download() {
    let url = serve_once(
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
        b"20\r\n01234567890123456789012345678901\r\n0\r\n\r\n",
    )
    .await;
    let lease = lease(RemoteIoLimits {
        max_archive_bytes: 16,
        ..RemoteIoLimits::default()
    })
    .await;
    let error = download(&url, &lease).await.unwrap_err();
    assert!(
        matches!(
            error,
            Error::ExecutorResourceLimit {
                resource: "download bytes",
                ..
            }
        ),
        "{error}"
    );
}

#[tokio::test]
async fn transient_header_and_body_stalls_recover_without_reusing_partial_bytes() {
    for stall_body in [false, true] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/artifact", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for attempt in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 4096];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                if attempt == 2 {
                    socket
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 8\r\nconnection: close\r\n\r\ncomplete")
                        .await
                        .unwrap();
                } else {
                    if stall_body {
                        socket
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 8\r\nconnection: close\r\n\r\nbad")
                            .await
                            .unwrap();
                    }
                    assert_eq!(socket.read(&mut request).await.unwrap(), 0);
                }
            }
        });
        let workspace = tempfile::tempdir().unwrap();
        let lease = lease(RemoteIoLimits {
            stall_timeout: Duration::from_millis(100),
            max_staging_bytes: 64 * 1024,
            ..RemoteIoLimits::default()
        })
        .await;
        tokio::time::timeout(
            Duration::from_secs(10),
            fetch(
                workspace.path(),
                &[url],
                &sha256_integrity(b"complete"),
                None,
                0,
                &lease,
            ),
        )
        .await
        .expect("download retries did not finish")
        .unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join("vendor/out")).unwrap(),
            b"complete"
        );
        server.await.unwrap();
        assert_eq!(
            std::fs::read_dir(workspace.path().join("vendor"))
                .unwrap()
                .count(),
            1,
            "partial archives survived the retries"
        );
        tokio::time::timeout(Duration::from_secs(1), lease.acquire_staging(64 * 1024))
            .await
            .expect("retries leaked staging")
            .unwrap();
    }
}

#[tokio::test]
async fn a_body_that_stops_arriving_exhausts_its_retries() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/artifact", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 4096];
            assert!(socket.read(&mut request).await.unwrap() > 0);
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\nconnection: close\r\n\r\npartial",
                )
                .await
                .unwrap();
            assert_eq!(socket.read(&mut request).await.unwrap(), 0);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err(),
            "download exceeded three attempts"
        );
    });
    let lease = lease(RemoteIoLimits {
        stall_timeout: Duration::from_millis(500),
        ..RemoteIoLimits::default()
    })
    .await;
    let error = tokio::time::timeout(Duration::from_secs(10), download(&url, &lease))
        .await
        .expect("the stalled download was not bounded")
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::ExecutorStalled {
                phase: "download",
                ..
            }
        ),
        "{error}"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn download_retries_share_the_absolute_deadline() {
    for budget in [Duration::from_millis(200), Duration::from_millis(450)] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/artifact", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 4096];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                assert_eq!(socket.read(&mut request).await.unwrap(), 0);
            }
        });
        let lease = lease(RemoteIoLimits {
            stall_timeout: Duration::from_millis(100),
            artifact_download_timeout: budget,
            ..RemoteIoLimits::default()
        })
        .await;
        let error = tokio::time::timeout(Duration::from_secs(5), download(&url, &lease))
            .await
            .expect("retries reset the absolute deadline")
            .unwrap_err();
        server.abort();
        assert!(
            matches!(error, Error::Timeout(timeout) if timeout == budget),
            "{error}"
        );
    }
}

#[tokio::test]
async fn a_download_that_keeps_trickling_fails_at_the_absolute_deadline() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/archive.zip", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\n")
            .await
            .unwrap();
        // One byte every 20 ms: always progress, never complete.
        while socket.write_all(b"x").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let budget = Duration::from_millis(300);
    let lease = lease(RemoteIoLimits {
        stall_timeout: Duration::from_secs(5),
        artifact_download_timeout: budget,
        ..RemoteIoLimits::default()
    })
    .await;
    let started = std::time::Instant::now();
    let error = tokio::time::timeout(Duration::from_secs(10), download(&url, &lease))
        .await
        .expect("the trickling download was not bounded")
        .unwrap_err();
    assert!(
        matches!(error, Error::Timeout(timeout) if timeout == budget),
        "{error}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the stall timeout fired instead of the deadline"
    );
}

#[tokio::test]
async fn staging_below_the_archive_and_expansion_bound_fails_closed() {
    let limits = RemoteIoLimits {
        max_archive_bytes: 1024 * 1024,
        max_staging_bytes: 1024 * 1024,
        ..RemoteIoLimits::default()
    };
    let lease = lease(limits).await;
    // Undeclared: the archive limit twice over.
    let undeclared = serve_once(
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
        b"a\r\n0123456789\r\n0\r\n\r\n",
    )
    .await;
    // Declared: 64 KiB, which may expand to the whole 1 MiB limit.
    let declared = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 65536\r\n\r\n", b"").await;
    for url in [undeclared, declared] {
        let error = download(&url, &lease).await.unwrap_err();
        assert!(
            matches!(error, Error::ResourceRequirementUnsatisfied { .. }),
            "{error}"
        );
    }
}

#[test]
fn a_cancelled_archive_write_keeps_its_file_staging_and_admission_until_it_finishes() {
    use std::sync::mpsc;

    const BOUND: Duration = Duration::from_secs(30);

    // One blocking thread, so a write queues behind the blocker below.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let resources =
            ExecutorResources::new(Arc::new(ResourcePool::new(ResourceLimits::new(1, 1 << 30))))
                .with_remote_io_limits(RemoteIoLimits {
                    max_staging_bytes: 1024 * 1024,
                    ..RemoteIoLimits::default()
                });
        let request = ResourceRequest::default();
        let lease = resources.acquire(Executor::Local, &request).await;
        let staging = lease.acquire_staging(1024 * 1024).await.unwrap();
        let directory = tempfile::tempdir().unwrap();
        let archive = Arc::new(super::DownloadedArchive {
            file: tempfile::NamedTempFile::new_in(directory.path()).unwrap(),
            _staging: Some(staging),
        });
        let path = archive.file.path().to_path_buf();

        let (started, blocker_started) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = released.recv_timeout(BOUND);
        });
        blocker_started.recv_timeout(BOUND).unwrap();

        let mut write = Box::pin(super::write_archive_chunk(
            Some(&lease),
            archive,
            "archive",
            b"payload".to_vec(),
        ));
        assert!(futures::poll!(&mut write).is_pending());
        drop(write);
        drop(lease);

        let observer = resources.acquire_materialization().await;
        let mut staging_wait = Box::pin(observer.acquire_staging(64 * 1024));
        let mut admission_wait = Box::pin(resources.acquire(Executor::Local, &request));
        let file_kept = path.exists();
        let staging_kept = futures::poll!(&mut staging_wait).is_pending();
        let admission_kept = futures::poll!(&mut admission_wait).is_pending();

        release.send(()).unwrap();
        blocker.await.unwrap();
        assert!(file_kept, "the archive was deleted under a queued write");
        assert!(staging_kept, "staging was released under a queued write");
        assert!(
            admission_kept,
            "admission was released under a queued write"
        );
        tokio::time::timeout(BOUND, staging_wait)
            .await
            .expect("staging outlived the write")
            .expect("staging fits");
        tokio::time::timeout(BOUND, admission_wait)
            .await
            .expect("admission outlived the write");
        assert!(!path.exists(), "the archive outlived its last writer");
    });
}

fn zip_of(name: &str, contents: &[u8], method: zip::CompressionMethod) -> Vec<u8> {
    use std::io::Write as _;

    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive
        .start_file(
            name,
            zip::write::SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
    archive.write_all(contents).unwrap();
    archive.finish().unwrap().into_inner()
}

/// Serve `body` once with its length declared.
async fn serve_archive(body: Vec<u8>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 4096];
        let _ = socket.read(&mut request).await;
        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len());
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(&body).await.unwrap();
        let _ = socket.read(&mut request).await;
    });
    format!("http://{address}/archive.zip")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

async fn download_into(
    workspace: &std::path::Path,
    url: &str,
    sha256: &str,
    lease: &ExecutionPermit,
) -> crate::Result<()> {
    fetch(
        workspace,
        &[url.to_string()],
        &Integrity::new("sha256", sha256).unwrap(),
        Some(ExtractFormat::Zip),
        0,
        lease,
    )
    .await
}

async fn fetch(
    workspace: &std::path::Path,
    urls: &[String],
    integrity: &Integrity,
    extract: Option<ExtractFormat>,
    strip_components: u32,
    lease: &ExecutionPermit,
) -> crate::Result<()> {
    super::download(
        super::DownloadRequest {
            urls,
            integrity,
            extract,
            strip_components,
            executables: &[],
            request_headers: &std::collections::BTreeMap::new(),
            destination: &WorkspacePath::try_from("vendor/out").unwrap(),
            authorization_env: None,
        },
        workspace,
        Some(lease),
    )
    .await
}

#[cfg(unix)]
#[tokio::test]
async fn file_mirrors_reject_pipes_without_waiting_for_a_writer() {
    use std::os::unix::fs::OpenOptionsExt as _;

    let workspace = tempfile::tempdir().unwrap();
    let fifo = workspace.path().join("mirror.fifo");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let url = reqwest::Url::from_file_path(&fifo).unwrap().to_string();
    let lease = lease(RemoteIoLimits::default()).await;
    let mut run = Box::pin(download(&url, &lease));
    let result = tokio::time::timeout(Duration::from_secs(1), &mut run).await;
    if result.is_err() {
        let _writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        let _ = run.await;
        panic!("file mirror waited for a FIFO writer");
    }
    let error = result.unwrap().unwrap_err();
    assert!(error.to_string().contains("regular file"), "{error}");
}

#[tokio::test]
async fn small_known_length_downloads_reserve_side_by_side() {
    // Two 64 KiB staging units each: the declared kibibyte plus its 64 KiB
    // expansion. The pool holds exactly two such reservations, and none
    // sized for an undeclared length.
    let limits = RemoteIoLimits {
        max_staging_bytes: 256 * 1024,
        ..RemoteIoLimits::default()
    };
    assert_eq!(
        super::download_staging_bytes(Some(1024), limits),
        1024 + 64 * 1024
    );
    assert_eq!(
        super::download_staging_bytes(None, limits),
        2 * limits.max_archive_bytes
    );
    let lease = lease(limits).await;
    let first = lease
        .acquire_staging(super::download_staging_bytes(Some(1024), limits))
        .await
        .unwrap();
    let second = tokio::time::timeout(
        Duration::from_secs(5),
        lease.acquire_staging(super::download_staging_bytes(Some(1024), limits)),
    )
    .await
    .expect("a second small reservation waited for the first")
    .unwrap();
    drop((first, second));

    // End to end: two real downloads under that pool at once.
    let bytes = zip_of("file.txt", b"hello", zip::CompressionMethod::Stored);
    let sha256 = sha256_hex(&bytes);
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (url_one, url_two) = (
        serve_archive(bytes.clone()).await,
        serve_archive(bytes).await,
    );
    let (first, second) = tokio::join!(
        download_into(one.path(), &url_one, &sha256, &lease),
        download_into(two.path(), &url_two, &sha256, &lease),
    );
    first.unwrap();
    second.unwrap();
    for workspace in [&one, &two] {
        assert_eq!(
            std::fs::read(workspace.path().join("vendor/out/file.txt")).unwrap(),
            b"hello"
        );
    }
}

#[tokio::test]
async fn compression_beyond_the_ratio_is_refused_before_writing() {
    let bytes = zip_of(
        "zeros.bin",
        &vec![0_u8; 1024 * 1024],
        zip::CompressionMethod::Deflated,
    );
    let bound = bytes.len() as u64 * 64;
    assert!(
        bound < 1024 * 1024,
        "the fixture must compress past the ratio"
    );
    let sha256 = sha256_hex(&bytes);
    let url = serve_archive(bytes).await;
    let workspace = tempfile::tempdir().unwrap();
    let lease = lease(RemoteIoLimits::default()).await;
    let error = download_into(workspace.path(), &url, &sha256, &lease)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::ExecutorResourceLimit {
                resource: "extracted bytes",
                limit,
                ..
            } if limit == bound
        ),
        "{error}"
    );
    assert!(!workspace.path().join("vendor/out").exists());
    let leftovers = std::fs::read_dir(workspace.path().join("vendor"))
        .unwrap()
        .count();
    assert_eq!(leftovers, 0, "extraction left staging behind");
}

fn tar_gz_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, contents) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        builder.append_data(&mut header, path, *contents).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// A tar whose single entry has `name` and `kind` written straight into the
/// header, so names the builder would refuse, such as `../x`, reach the
/// extractor.
fn raw_tar_of(name: &str, kind: tar::EntryType, link: &str, contents: &[u8]) -> Vec<u8> {
    let mut header = tar::Header::new_old();
    header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
    header.set_entry_type(kind);
    header.set_size(contents.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    let mut builder = tar::Builder::new(Vec::new());
    builder.append(&header, contents).unwrap();
    builder.into_inner().unwrap()
}

fn sha256_integrity(bytes: &[u8]) -> Integrity {
    Integrity::new("sha256", &sha256_hex(bytes)).unwrap()
}

#[test]
fn tar_metadata_cannot_borrow_the_file_expansion_budget() {
    let workspace = tempfile::tempdir().unwrap();
    let archive = workspace.path().join("metadata.tar");
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::XHeader);
    header.set_size(2048);
    header.set_mode(0o644);
    builder
        .append_data(
            &mut header,
            "pax",
            format!("2048 comment={}\n", "a".repeat(2034)).as_bytes(),
        )
        .unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(0);
    header.set_mode(0o644);
    builder.append_data(&mut header, "file", &b""[..]).unwrap();
    std::fs::write(&archive, builder.into_inner().unwrap()).unwrap();
    let result = super::extract_tar_archive(
        &archive,
        ExtractFormat::Tar,
        &workspace.path().join("out"),
        0,
        RemoteIoLimits {
            max_metadata_bytes: 1024,
            ..RemoteIoLimits::default()
        },
        8192,
    );
    assert!(result.is_err(), "oversized extension metadata was accepted");
}

#[test]
fn tar_stream_budget_never_turns_truncation_into_success() {
    let workspace = tempfile::tempdir().unwrap();
    let archive = workspace.path().join("directories.tar");
    let mut builder = tar::Builder::new(Vec::new());
    for directory in ["a", "b", "c"] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        builder
            .append_data(&mut header, directory, &b""[..])
            .unwrap();
    }
    std::fs::write(&archive, builder.into_inner().unwrap()).unwrap();
    let result = super::extract_tar_archive(
        &archive,
        ExtractFormat::Tar,
        &workspace.path().join("out"),
        0,
        RemoteIoLimits {
            max_metadata_bytes: 512,
            ..RemoteIoLimits::default()
        },
        512,
    );
    assert!(
        result.is_err(),
        "archive succeeded after silently omitting c/"
    );
}

#[test]
fn tar_global_pax_consumes_local_size_before_the_next_member() {
    let workspace = tempfile::tempdir().unwrap();
    let archive = workspace.path().join("mixed-pax.tar");
    let mut builder = tar::Builder::new(Vec::new());
    let long_link = vec![b'a'; 1024 * 1024];
    for (kind, name, contents) in [
        (tar::EntryType::XHeader, "local", &b"9 size=0\n"[..]),
        (tar::EntryType::XGlobalHeader, "global", &b""[..]),
        (tar::EntryType::Directory, "dir", &[0; 512][..]),
        (tar::EntryType::GNULongLink, "long", long_link.as_slice()),
        (tar::EntryType::Regular, "file", &b""[..]),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(contents.len() as u64);
        header.set_mode(0o755);
        builder.append_data(&mut header, name, contents).unwrap();
    }
    std::fs::write(&archive, builder.into_inner().unwrap()).unwrap();
    let result = super::extract_tar_archive(
        &archive,
        ExtractFormat::Tar,
        &workspace.path().join("out"),
        0,
        RemoteIoLimits {
            max_metadata_bytes: 4096,
            ..RemoteIoLimits::default()
        },
        512,
    );
    assert!(result.is_err(), "mixed PAX headers hid oversized metadata");
}

const MISSING: &str = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";

#[tokio::test]
async fn a_tar_gz_package_lands_without_its_top_level_directory() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = tar_gz_of(&[
        ("demo-1.0.0/Cargo.toml", b"[package]"),
        ("demo-1.0.0/src/lib.rs", b"pub fn demo() {}"),
    ]);
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::TarGz),
        1,
        &lease,
    )
    .await
    .unwrap();
    let out = workspace.path().join("vendor/out");
    assert_eq!(std::fs::read(out.join("Cargo.toml")).unwrap(), b"[package]");
    assert_eq!(
        std::fs::read(out.join("src/lib.rs")).unwrap(),
        b"pub fn demo() {}"
    );
    assert!(!out.join("demo-1.0.0").exists());
}

#[tokio::test]
async fn stripping_goes_by_position_and_skips_shallower_entries() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = tar_gz_of(&[
        ("pax_like_top_file", b"skipped"),
        ("node/index.d.ts", b"types"),
        ("node/bin/cli", b"#!/bin/sh"),
    ]);
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::TarGz),
        1,
        &lease,
    )
    .await
    .unwrap();
    let out = workspace.path().join("vendor/out");
    assert_eq!(std::fs::read(out.join("index.d.ts")).unwrap(), b"types");
    assert!(out.join("bin/cli").is_file());
    assert!(!out.join("pax_like_top_file").exists());
    assert!(!out.join("node").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn tar_entries_keep_their_executable_bit() {
    use std::os::unix::fs::PermissionsExt as _;
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let mut builder = tar::Builder::new(Vec::new());
    for (path, mode) in [("package/bin/run", 0o755), ("package/lib.js", 0o644)] {
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(mode);
        builder.append_data(&mut header, path, &b"x"[..]).unwrap();
    }
    let body = builder.into_inner().unwrap();
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::Tar),
        1,
        &lease,
    )
    .await
    .unwrap();
    let mode = |path: &str| {
        std::fs::metadata(workspace.path().join("vendor/out").join(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("bin/run"), 0o755);
    assert_eq!(mode("lib.js"), 0o644);
}

/// A release's program runs whatever its archive says about permissions, and
/// a program that is not in an archive gets its name.
#[cfg(unix)]
#[tokio::test]
async fn executables_are_marked_in_every_format_and_must_exist() {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    let lease = lease(RemoteIoLimits::default()).await;
    let gz = tar_gz_of(&[("tool-1/bin/tool", b"run"), ("tool-1/README", b"read")]);
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(gz.as_slice())
        .read_to_end(&mut plain)
        .unwrap();
    let mut xz = liblzma::write::XzEncoder::new(Vec::new(), 9);
    xz.write_all(&plain).unwrap();
    let zst = zstd::encode_all(plain.as_slice(), 3).unwrap();
    for (body, extract, strip_components, name, missing) in [
        (gz.clone(), Some(ExtractFormat::TarGz), 1, "bin/tool", None),
        (
            xz.finish().unwrap(),
            Some(ExtractFormat::TarXz),
            1,
            "bin/tool",
            None,
        ),
        (zst, Some(ExtractFormat::TarZst), 1, "bin/tool", None),
        (b"run".to_vec(), None, 0, "tool", None),
        (
            gz,
            Some(ExtractFormat::TarGz),
            1,
            "tool",
            Some("holds no file `tool`"),
        ),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let integrity = sha256_integrity(&body);
        let result = super::download(
            super::DownloadRequest {
                urls: &[serve_archive(body).await],
                integrity: &integrity,
                extract,
                strip_components,
                executables: &[name.to_string()],
                request_headers: &std::collections::BTreeMap::new(),
                destination: &WorkspacePath::try_from("out").unwrap(),
                authorization_env: None,
            },
            workspace.path(),
            Some(&lease),
        )
        .await;
        let out = workspace.path().join("out");
        if let Some(message) = missing {
            assert!(result.unwrap_err().to_string().contains(message));
            assert!(!out.exists());
            continue;
        }
        result.unwrap();
        assert_eq!(std::fs::read(out.join(name)).unwrap(), b"run");
        let mode = |path| {
            std::fs::metadata(out.join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(name), 0o755);
        if extract.is_some() {
            assert_eq!(mode("README"), 0o644);
        }
    }
}

#[tokio::test]
async fn a_zip_honours_the_stripped_prefix_too() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = zip_of("root/inner.txt", b"zipped", zip::CompressionMethod::Stored);
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::Zip),
        1,
        &lease,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("vendor/out/inner.txt")).unwrap(),
        b"zipped"
    );
}

#[tokio::test]
async fn a_single_file_download_is_kept_byte_for_byte() {
    use sha1::Digest as _;
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = b"PK\x03\x04 not unpacked".to_vec();
    let integrity = Integrity::new("sha1", &hex::encode(sha1::Sha1::digest(&body))).unwrap();
    let url = serve_archive(body.clone()).await;
    fetch(workspace.path(), &[url], &integrity, None, 0, &lease)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("vendor/out")).unwrap(),
        body
    );
}

#[tokio::test]
async fn a_missing_or_corrupt_mirror_falls_through_to_the_next() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = b"the real bytes".to_vec();
    let integrity = sha256_integrity(&body);
    let urls = vec![
        serve_once(MISSING, b"").await,
        serve_archive(b"tampered bytes".to_vec()).await,
        serve_archive(body.clone()).await,
    ];
    fetch(workspace.path(), &urls, &integrity, None, 0, &lease)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("vendor/out")).unwrap(),
        body
    );
}

#[tokio::test]
async fn a_file_url_mirror_is_read_from_the_host() {
    use base64::Engine as _;
    use sha2::Digest as _;
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let host = tempfile::tempdir().unwrap();
    let body = tar_gz_of(&[("package/package.json", b"{}")]);
    let cached = host.path().join("left-pad-1.3.0.tgz");
    std::fs::write(&cached, &body).unwrap();
    let sri = format!(
        "sha512-{}",
        base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&body))
    );
    let urls = vec![format!("file://{}", cached.display())];
    fetch(
        workspace.path(),
        &urls,
        &Integrity::from_sri(&sri).unwrap(),
        Some(ExtractFormat::TarGz),
        1,
        &lease,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(workspace.path().join("vendor/out/package.json")).unwrap(),
        b"{}"
    );
}

#[tokio::test]
async fn every_mirror_failing_names_each_one() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let urls = vec![
        serve_once(MISSING, b"").await,
        serve_archive(b"tampered".to_vec()).await,
    ];
    let error = fetch(
        workspace.path(),
        &urls,
        &sha256_integrity(b"expected"),
        None,
        0,
        &lease,
    )
    .await
    .unwrap_err()
    .to_string();
    for url in &urls {
        assert!(error.contains(url.as_str()), "{error} omits {url}");
    }
    assert!(error.contains("404"), "{error}");
    assert!(error.contains("checksum"), "{error}");
}

#[tokio::test]
async fn tar_entries_that_escape_the_destination_are_refused() {
    for body in [
        raw_tar_of("../escaped", tar::EntryType::Regular, "", b"x"),
        raw_tar_of("link", tar::EntryType::Symlink, "../../outside", b""),
    ] {
        let lease = lease(RemoteIoLimits::default()).await;
        let workspace = tempfile::tempdir().unwrap();
        let integrity = sha256_integrity(&body);
        let url = serve_archive(body).await;
        let result = fetch(
            workspace.path(),
            &[url],
            &integrity,
            Some(ExtractFormat::Tar),
            0,
            &lease,
        )
        .await;
        assert!(result.is_err(), "an escaping entry was extracted");
        assert!(!workspace.path().join("escaped").exists());
        assert!(!workspace.path().join("vendor/out").exists());
    }
}

#[tokio::test]
async fn hard_links_are_skipped_not_followed() {
    let lease = lease(RemoteIoLimits::default()).await;
    let workspace = tempfile::tempdir().unwrap();
    let body = raw_tar_of("hard", tar::EntryType::Link, "/etc/passwd", b"");
    let integrity = sha256_integrity(&body);
    let url = serve_archive(body).await;
    fetch(
        workspace.path(),
        &[url],
        &integrity,
        Some(ExtractFormat::Tar),
        0,
        &lease,
    )
    .await
    .unwrap();
    let out = workspace.path().join("vendor/out");
    assert!(out.is_dir());
    assert!(std::fs::symlink_metadata(out.join("hard")).is_err());
}

#[test]
fn a_download_reuses_nothing_from_a_runtime_that_has_ended() {
    use std::io::{Read as _, Write as _};

    const BODY: &[u8] = b"kept alive";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut chunk = [0_u8; 1024];
                while let Ok(read @ 1..) = socket.read(&mut chunk) {
                    request.extend_from_slice(&chunk[..read]);
                    if request.ends_with(b"\r\n\r\n") {
                        request.clear();
                        let head =
                            format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", BODY.len());
                        if socket.write_all(head.as_bytes()).is_err()
                            || socket.write_all(BODY).is_err()
                        {
                            return;
                        }
                    }
                }
            });
        }
    });
    let integrity = sha256_integrity(BODY);
    for _ in 0..3 {
        let workspace = tempfile::tempdir().unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let lease = lease(RemoteIoLimits::default()).await;
                let download = fetch(
                    workspace.path(),
                    std::slice::from_ref(&url),
                    &integrity,
                    None,
                    0,
                    &lease,
                );
                tokio::time::timeout(Duration::from_secs(30), download)
                    .await
                    .expect("download finished")
                    .unwrap();
            });
        assert_eq!(
            std::fs::read(workspace.path().join("vendor/out")).unwrap(),
            BODY
        );
    }
}

#[cfg(unix)]
fn nar_fields(fields: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        out.extend((field.len() as u64).to_le_bytes());
        out.extend(field.as_bytes());
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

#[cfg(unix)]
fn nar_with_link(target: &str) -> Vec<u8> {
    nar_fields(&[
        "nix-archive-1",
        "(",
        "type",
        "directory",
        "entry",
        "(",
        "name",
        "link",
        "node",
        "(",
        "type",
        "symlink",
        "target",
        target,
        ")",
        ")",
        ")",
    ])
}

#[cfg(unix)]
async fn fetch_nar(
    workspace: &std::path::Path,
    mirrors: &[Vec<u8>],
    integrity: &Integrity,
) -> crate::Result<()> {
    let urls = mirrors
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            let path = workspace.join(format!("mirror-{index}"));
            std::fs::write(&path, bytes).unwrap();
            reqwest::Url::from_file_path(path).unwrap().to_string()
        })
        .collect::<Vec<_>>();
    let lease = lease(RemoteIoLimits::default()).await;
    super::download(
        super::DownloadRequest {
            urls: &urls,
            integrity,
            extract: Some(ExtractFormat::Nar),
            strip_components: 0,
            executables: &[],
            request_headers: &std::collections::BTreeMap::new(),
            destination: &WorkspacePath::try_from("unpacked").unwrap(),
            authorization_env: None,
        },
        workspace,
        Some(&lease),
    )
    .await
}

#[cfg(unix)]
#[tokio::test]
async fn a_content_pin_accepts_any_compression_and_only_the_pinned_content() {
    use std::io::Write as _;

    let nar = nar_with_link("other/file");
    let other = nar_with_link("other/else");
    let integrity = sha256_integrity(&nar);
    let mut xz = liblzma::write::XzEncoder::new(Vec::new(), 1);
    xz.write_all(&nar).unwrap();
    let zstd = |bytes: &[u8]| zstd::encode_all(bytes, 3).unwrap();
    let mut trailing = nar.clone();
    trailing.push(0);
    for served in [
        vec![nar.clone()],
        vec![xz.finish().unwrap()],
        vec![zstd(&nar)],
        // A mirror with other content moves on to the next one.
        vec![zstd(&other), zstd(&nar)],
    ] {
        let workspace = tempfile::tempdir().unwrap();
        fetch_nar(workspace.path(), &served, &integrity)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_link(workspace.path().join("unpacked/link")).unwrap(),
            std::path::Path::new("other/file")
        );
    }
    for (served, message) in [
        (vec![zstd(&other)], "does not match its pin"),
        (vec![zstd(&trailing)], "trailing bytes"),
        (vec![zstd(&nar)[..40].to_vec()], "reading NAR"),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let error = fetch_nar(workspace.path(), &served, &integrity)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
        assert!(!workspace.path().join("unpacked").exists());
    }
    // The pin does not make a link that leaves the output acceptable.
    let outside = nar_with_link("/elsewhere/file");
    let workspace = tempfile::tempdir().unwrap();
    let error = fetch_nar(
        workspace.path(),
        std::slice::from_ref(&outside),
        &sha256_integrity(&outside),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("outside the destination"), "{error}");
}
