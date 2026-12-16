use std::io;
use std::path::{Path, PathBuf};

use tokio::net::{UnixListener, UnixStream};

pub(super) fn bind(path: &Path) -> io::Result<UnixListener> {
    let (address, _directory) = address(path)?;
    UnixListener::bind(address)
}

pub(super) async fn connect(path: &Path) -> io::Result<UnixStream> {
    let (address, _directory) = address(path)?;
    UnixStream::connect(address).await
}

fn address(path: &Path) -> io::Result<(PathBuf, Option<std::fs::File>)> {
    #[cfg(target_os = "linux")]
    if path.as_os_str().len() >= 100 {
        use std::os::fd::AsRawFd;

        // Keep the socket in its private directory while fitting sun_path.
        let directory = std::fs::File::open(path.parent().expect("tracker socket directory"))?;
        let address = Path::new("/proc/self/fd")
            .join(directory.as_raw_fd().to_string())
            .join(path.file_name().expect("tracker socket filename"));
        return Ok((address, Some(directory)));
    }
    Ok((path.to_path_buf(), None))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn exchanges_data_with_short_and_long_socket_directories() {
        let temporary = tempfile::tempdir().unwrap();
        for length in [1, 180] {
            let directory = temporary.path().join("d".repeat(length));
            std::fs::create_dir(&directory).unwrap();
            let socket = directory.join("tracker.sock");
            let listener = bind(&socket).unwrap();
            let (mut client, (mut server, _)) =
                tokio::try_join!(connect(&socket), listener.accept()).unwrap();
            client.write_all(b"snapshot").await.unwrap();
            let mut received = [0; 8];
            server.read_exact(&mut received).await.unwrap();
            assert_eq!(&received, b"snapshot");
            assert!(socket.exists());
        }
    }
}
