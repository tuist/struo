//! The Struo build an orchestrator runs, and the toolchain guards it needs
//! beside it.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use futures::StreamExt as _;
use struo_core::Orchestrator;

use super::ROOT;
use crate::cli::{Output, CLI_VERSION};

const RELEASES: &str = "https://github.com/tuist/struo/releases/download";

/// The platform orchestrators run.
const TARGET: &str = "x86_64-unknown-linux-gnu";

/// Struo looks for its guards next to its executable, under these names.
const GUARD: &str = "struo-toolchain-guard";

/// Unpack the build on first use, then become it. Only one run at a time uses an
/// orchestrator, but it can be stopped halfway, so the finished directory is
/// moved into place.
pub(super) const START: &str = r#"d="${0%/*}"; [ -x "$0" ] || { rm -rf "$d.new" && mkdir -p "$d.new" && tar --zstd -xf "$d.tar.zst" -C "$d.new" && mv -T "$d.new" "$d" && rm -f "$d.tar.zst"; } && exec "$0" "$@""#;

/// The files of one build, `struo` first, and what identifies them.
#[derive(Clone)]
pub(super) struct Build {
    files: Vec<(String, PathBuf)>,
    pub id: String,
}

impl Build {
    fn read(struo: &Path) -> Result<Self> {
        let mut guards = Vec::new();
        for entry in std::fs::read_dir(struo.parent().context("finding Struo's directory")?)? {
            let entry = entry?;
            if let Ok(name) = entry.file_name().into_string() {
                // Cargo leaves `struo-toolchain-guard.d` beside a source build.
                if name.starts_with(GUARD) && !name.contains('.') && entry.path().is_file() {
                    guards.push((name, entry.path()));
                }
            }
        }
        guards.sort();
        let mut files = vec![("struo".to_owned(), struo.to_path_buf())];
        files.extend(guards);
        let mut hasher = blake3::Hasher::new();
        for (name, path) in &files {
            hasher.update(name.as_bytes());
            hasher.update(&[0]);
            hasher.update(super::worktree::digest(path)?.as_bytes());
        }
        let id = hasher.finalize().to_hex().to_string();
        Ok(Self { files, id })
    }

    fn pack(&self, output: std::fs::File) -> std::io::Result<()> {
        let mut archive = tar::Builder::new(zstd::Encoder::new(output, 3)?);
        for (name, path) in &self.files {
            let mut file = std::fs::File::open(path)?;
            let mut header = tar::Header::new_gnu();
            header.set_size(file.metadata()?.len());
            header.set_mode(0o755);
            archive.append_data(&mut header, name, &mut file)?;
        }
        archive.into_inner()?.finish()?.flush()
    }

    /// Send the build, compressed to about a third of its size.
    pub(super) async fn send(&self, orchestrator: &dyn Orchestrator) -> struo_core::Result<()> {
        let failed = |source| struo_core::Error::FileAction {
            action: "compress",
            path: self.files[0].1.display().to_string(),
            source,
        };
        let compressed = tempfile::NamedTempFile::new().map_err(failed)?;
        let (build, output) = (self.clone(), compressed.reopen().map_err(failed)?);
        tokio::task::spawn_blocking(move || build.pack(output))
            .await
            .map_err(|error| failed(std::io::Error::other(error)))?
            .map_err(failed)?;
        orchestrator
            .upload(
                compressed.path(),
                &format!("{}.tar.zst", directory(&self.id)),
            )
            .await
    }
}

fn directory(id: &str) -> String {
    format!("{ROOT}/struo-{}", &id[..16])
}

/// Where the build `id` runs from on the orchestrator.
pub(super) fn remote_struo(id: &str) -> String {
    format!("{}/struo", directory(id))
}

/// The build to send: `STRUO_ORCHESTRATOR_BINARY`, this one when it runs on the
/// orchestrators' platform too, or else that platform's build of this release.
pub(super) async fn locate(cache: &Path, output: Output) -> Result<Build> {
    let struo = if let Some(path) = std::env::var_os("STRUO_ORCHESTRATOR_BINARY") {
        let path = PathBuf::from(path);
        ensure!(
            path.is_file(),
            "STRUO_ORCHESTRATOR_BINARY names `{}`, which is not a file",
            path.display()
        );
        path
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        std::env::current_exe().context("finding this Struo binary")?
    } else {
        released(RELEASES, CLI_VERSION, cache, output).await?
    };
    tokio::task::spawn_blocking(move || Build::read(&struo)).await?
}

/// The orchestrators' build of release `version`, downloaded on first use.
async fn released(base: &str, version: &str, cache: &Path, output: Output) -> Result<PathBuf> {
    const REMEDY: &str = "set STRUO_ORCHESTRATOR_BINARY to a linux/x86_64 build of the same source, or pass `--no-orchestrator` to build or test from this computer";
    ensure!(
        version != "0.0.0",
        "the orchestrator runs linux/x86_64, and this Struo was built from source, so no release matches it; {REMEDY}"
    );
    let installed = cache.join(version);
    let struo = installed.join("struo");
    if struo.is_file() {
        return Ok(struo);
    }
    output.note(&format!("downloading Struo {version} for the orchestrator"));
    download(base, version, cache, &installed)
        .await
        .with_context(|| {
            format!("could not download Struo {version} for the orchestrator; {REMEDY}")
        })?;
    Ok(struo)
}

async fn download(base: &str, version: &str, cache: &Path, installed: &Path) -> Result<()> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    let url = format!("{base}/{version}/struo-{version}-{TARGET}.tar.gz");
    let checksum = client.get(format!("{url}.sha256")).send().await?;
    let checksum = checksum.error_for_status()?.text().await?;
    let expected = checksum
        .split_whitespace()
        .next()
        .context("the release's checksum file is empty")?
        .to_owned();

    std::fs::create_dir_all(cache)?;
    let archive = tempfile::NamedTempFile::new_in(cache)?;
    let mut file = tokio::fs::File::from_std(archive.reopen()?);
    let mut body = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .bytes_stream();
    while let Some(chunk) = body.next().await {
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk?).await?;
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;

    let (cache, installed) = (cache.to_path_buf(), installed.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let actual = struo_core::file_sha256_hex(archive.path())?;
        ensure!(
            actual == expected,
            "its SHA-256 is {actual}, but the release lists {expected}"
        );
        let unpacked = tempfile::tempdir_in(&cache)?;
        tar::Archive::new(flate2::read::GzDecoder::new(archive.reopen()?))
            .unpack(unpacked.path())?;
        ensure!(
            unpacked.path().join("struo").is_file(),
            "the release archive has no `struo`"
        );
        // Another run may have finished first, with the same files.
        if let Err(error) = std::fs::rename(unpacked.path(), &installed) {
            ensure!(installed.join("struo").is_file(), error);
        }
        Ok(())
    })
    .await?
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;
    use crate::cli::Format;

    const NAME: &str = "struo-9.9.9-x86_64-unknown-linux-gnu.tar.gz";

    fn release() -> Vec<u8> {
        let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for name in ["struo", GUARD, "struo-toolchain-guard-aarch64-apple-darwin"] {
            let mut header = tar::Header::new_gnu();
            header.set_size(name.len() as u64);
            header.set_mode(0o755);
            archive
                .append_data(&mut header, name, name.as_bytes())
                .unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    /// Serve `files` by path and record what was asked for.
    async fn serve(files: BTreeMap<String, Vec<u8>>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = vec![0; 4096];
                let read = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap().to_owned();
                let (status, body) = match files.get(&path) {
                    Some(body) => ("200 OK", body.clone()),
                    None => ("404 Not Found", Vec::new()),
                };
                log.lock().unwrap().push(path);
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            }
        });
        (base, asked)
    }

    fn quiet() -> Output {
        Output::new(Format::Human, true)
    }

    #[tokio::test]
    async fn the_matching_release_is_downloaded_once_and_sent_with_its_guards() {
        let archive = release();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), &archive).unwrap();
        let sum = struo_core::file_sha256_hex(file.path()).unwrap();
        let (base, asked) = serve(BTreeMap::from([
            (format!("/9.9.9/{NAME}"), archive),
            (
                format!("/9.9.9/{NAME}.sha256"),
                format!("{sum}  {NAME}\n").into_bytes(),
            ),
        ]))
        .await;
        let cache = tempfile::tempdir().unwrap();
        let cache = cache.path().join("orchestrator");
        let first = released(&base, "9.9.9", &cache, quiet()).await.unwrap();
        let second = released(&base, "9.9.9", &cache, quiet()).await.unwrap();
        assert_eq!(first, second);
        assert_eq!(asked.lock().unwrap().len(), 2);

        let packed = tempfile::NamedTempFile::new().unwrap();
        let build = Build::read(&first).unwrap();
        build.pack(packed.reopen().unwrap()).unwrap();
        let mut sent = tar::Archive::new(zstd::Decoder::new(packed.reopen().unwrap()).unwrap());
        let sent = sent
            .entries()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                assert_eq!(entry.header().mode().unwrap(), 0o755);
                entry.path().unwrap().to_str().unwrap().to_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            sent,
            ["struo", GUARD, "struo-toolchain-guard-aarch64-apple-darwin"]
        );
    }

    #[tokio::test]
    async fn a_download_that_does_not_match_its_checksum_is_not_installed() {
        let (base, _) = serve(BTreeMap::from([
            (format!("/9.9.9/{NAME}"), release()),
            (
                format!("/9.9.9/{NAME}.sha256"),
                format!("{}  {NAME}\n", "0".repeat(64)).into_bytes(),
            ),
        ]))
        .await;
        let cache = tempfile::tempdir().unwrap();
        let error = released(&base, "9.9.9", cache.path(), quiet())
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("SHA-256"), "{error:#}");
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
    }
}
