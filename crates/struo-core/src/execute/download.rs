//! The `download` action: a bounded, verified fetch from an ordered list of
//! mirrors that keeps the file or unpacks a zip or tar archive into the
//! workspace.

mod nar;
pub use nar::unpack_nar_member;
mod tar_preflight;
mod zip_preflight;

#[cfg(test)]
mod tests;

use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt;

use crate::executor::staging::StagingPermit;
use crate::{
    Error, ExecutionPermit, Executor, ExtractFormat, Integrity, IntegrityAlgorithm, RemoteIoLimits,
    Result, WorkspacePath,
};

use super::fs::remove_path_blocking;
use super::{file_step, spawn_admitted};

pub(super) async fn download_file(
    url: &str,
    expected_sha256: &str,
    destination: &WorkspacePath,
    authorization_env: Option<&str>,
    workspace_root: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let integrity = Integrity::new("sha256", expected_sha256)
        .map_err(|reason| Error::InvalidDownloadFile { reason })?;
    download(
        DownloadRequest {
            urls: &[url.to_owned()],
            integrity: &integrity,
            extract: None,
            strip_components: 0,
            executables: &[],
            destination,
            request_headers: &std::collections::BTreeMap::new(),
            authorization_env,
        },
        workspace_root,
        lease,
    )
    .await
    .map_err(|error| match error {
        Error::InvalidDownloadAndExtract { reason } => Error::InvalidDownloadFile { reason },
        Error::FileAction { path, source, .. } => Error::FileAction {
            action: "download_file",
            path,
            source,
        },
        error => error,
    })
}

/// What one `download` action fetches and where it puts it.
pub(super) struct DownloadRequest<'a> {
    pub urls: &'a [String],
    pub integrity: &'a Integrity,
    pub extract: Option<ExtractFormat>,
    pub strip_components: u32,
    pub executables: &'a [String],
    pub destination: &'a WorkspacePath,
    pub request_headers: &'a std::collections::BTreeMap<String, String>,
    pub authorization_env: Option<&'a str>,
}

impl DownloadRequest<'_> {
    /// The pin covers the uncompressed archive, so only unpacking checks it.
    fn pins_content(&self) -> bool {
        self.extract == Some(ExtractFormat::Nar)
    }
}

/// Fetch the pinned content from the first mirror that serves it, then keep
/// it as a file or expand it into `destination`.
///
/// A mirror that is missing, unreachable, or serves other bytes only moves
/// the download on to the next one. Once the bytes match the pin, every
/// mirror would serve the same archive, so an extraction failure ends the
/// action instead. A pin on the uncompressed content is only checked while
/// unpacking, so there a failure moves on as well.
pub(super) async fn download(
    request: DownloadRequest<'_>,
    workspace_root: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    if request.urls.is_empty() {
        return Err(invalid("at least one URL is required"));
    }
    if request.extract.is_none() && request.strip_components > 0 {
        return Err(invalid("strip_components needs an archive to extract"));
    }
    validate_executables(request.extract, request.executables).map_err(invalid)?;
    super::fetch_response::validate_request_headers(request.request_headers)?;
    let absolute_destination = request.destination.resolve(workspace_root);
    let destination_parent = absolute_destination
        .parent()
        .ok_or_else(|| {
            invalid(format!(
                "destination `{}` has no parent directory",
                request.destination.as_str()
            ))
        })?
        .to_path_buf();
    let parent = destination_parent.clone();
    file_step(lease, "download", request.destination.as_str(), move || {
        std::fs::create_dir_all(parent)
    })
    .await?;

    let mut failures = Vec::new();
    for url in request.urls {
        let error = match fetch_verified(url, &request, &destination_parent, lease).await {
            Ok((archive, declared)) => {
                match publish(archive, declared, &request, &absolute_destination, lease).await {
                    Err(error) if request.pins_content() => error,
                    result => return result,
                }
            }
            Err(error @ Error::DownloadAuthorizationMissing { .. }) => return Err(error),
            Err(error) => error,
        };
        if request.urls.len() == 1 {
            return Err(error);
        }
        failures.push(error.to_string());
    }
    Err(invalid(format!(
        "no mirror served the pinned content: {}",
        failures.join("; ")
    )))
}

/// Keep or unpack a fetched archive, then move the result into place.
async fn publish(
    archive: Arc<DownloadedArchive>,
    declared: Option<u64>,
    request: &DownloadRequest<'_>,
    destination: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let absolute_destination = destination.to_path_buf();
    let destination_parent = destination.parent().unwrap_or(destination).to_path_buf();
    let content_pin = request.pins_content().then(|| request.integrity.clone());
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    let extract = request.extract;
    let strip_components = request.strip_components;
    let executables = request.executables.to_vec();
    spawn_admitted(lease, move || {
        // Owned here so the archive is deleted, and its staging released,
        // only after extraction stops.
        let archive = archive;
        let staging = tempfile::Builder::new()
            .prefix(".struo-download-")
            .tempdir_in(&destination_parent)
            .map_err(|source| file_error(&destination_parent, source))?;
        let staged_output = staging.path().join("output");
        match extract {
            None => {
                let file = match executables.first() {
                    Some(name) => {
                        std::fs::create_dir(&staged_output)
                            .map_err(|source| file_error(&staged_output, source))?;
                        staged_output.join(name)
                    }
                    None => staged_output.clone(),
                };
                std::fs::copy(archive.file.path(), &file)
                    .map_err(|source| file_error(&file, source))?;
                set_mode(&file, 0o644)?;
            }
            Some(ExtractFormat::Nar) if strip_components == 0 => nar::extract(
                archive.file.path(),
                &staged_output,
                limits,
                expansion_bound(declared, limits),
                content_pin.as_ref(),
            )?,
            Some(format) => extract_archive_contents(
                archive.file.path(),
                format,
                &staged_output,
                strip_components,
                limits,
                expansion_bound(declared, limits),
            )?,
        }
        for name in &executables {
            let file = staged_output.join(name);
            if !std::fs::metadata(&file).is_ok_and(|metadata| metadata.is_file()) {
                return Err(invalid(format!("the download holds no file `{name}`")));
            }
            set_mode(&file, 0o755)?;
        }
        remove_path_blocking(&absolute_destination)
            .map_err(|source| file_error(&absolute_destination, source))?;
        std::fs::rename(&staged_output, &absolute_destination)
            .map_err(|source| file_error(&absolute_destination, source))
    })
    .await
    .map_err(|source| Error::FileAction {
        action: "download",
        path: request.destination.as_str().to_string(),
        source: std::io::Error::other(source.to_string()),
    })??;
    Ok(())
}

/// Download `url` into a private file next to the destination and check it
/// against the pin. Returns the file and the length the source declared.
async fn fetch_verified(
    url: &str,
    request: &DownloadRequest<'_>,
    destination_parent: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<(Arc<DownloadedArchive>, Option<u64>)> {
    let parsed =
        reqwest::Url::parse(url).map_err(|source| invalid(format!("invalid URL: {source}")))?;
    let display_url = redacted_url(&parsed);
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(invalid(
            "URL user-info is not allowed; use authorization_env instead",
        ));
    }
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    let (archive, digest, declared) = match parsed.scheme() {
        "file" => {
            let source = parsed
                .to_file_path()
                .map_err(|()| invalid(format!("`{display_url}` is not an absolute file path")))?;
            copy_host_file(
                &source,
                request.integrity.algorithm,
                destination_parent,
                lease,
                limits,
            )
            .await
            .map_err(|error| invalid(format!("reading `{display_url}`: {error}")))?
        }
        "http" | "https" => {
            download_http(
                parsed,
                &display_url,
                request,
                destination_parent,
                lease,
                limits,
            )
            .await?
        }
        _ => {
            return Err(invalid(
                "URL must use HTTP, HTTPS, or an absolute file:// path",
            ));
        }
    };
    if !request.pins_content() && digest != request.integrity.hex {
        return Err(Error::DownloadChecksumMismatch {
            url: display_url,
            expected: format!(
                "{}:{}",
                request.integrity.algorithm.name(),
                request.integrity.hex
            ),
            actual: format!("{}:{digest}", request.integrity.algorithm.name()),
        });
    }
    Ok((archive, declared))
}

/// Checks the names of a download's `executables`: normal relative paths, and
/// without an archive the single name of the downloaded file.
pub use struo_foundation::validate_download_executables as validate_executables;

/// The environment variable an `authorization_env` names: `NAME`, which holds
/// the whole header, or `SCHEME NAME`, which holds only the credential.
pub(super) fn authorization_variable(reference: &str) -> &str {
    reference
        .split_once(' ')
        .map_or(reference, |(_, name)| name.trim())
}

/// The Authorization header an `authorization_env` stands for, or `None` when
/// its variable is unset or blank.
pub(super) fn authorization_value(reference: &str) -> Option<String> {
    let value = std::env::var(authorization_variable(reference))
        .ok()
        .filter(|value| !value.trim().is_empty())?;
    Some(match reference.split_once(' ') {
        Some((scheme, _)) => format!("{scheme} {}", value.trim()),
        None => value,
    })
}

/// The largest window HTTP/2 allows.
const MAX_HTTP2_WINDOW: u32 = (1 << 31) - 1;

fn http_client() -> Result<reqwest::Client> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    // Downloads from one origin share an HTTP/2 connection, and an archive
    // waiting for staging leaves its response unread. With the default window a
    // few of those stall every other download on the connection.
    let client = reqwest::Client::builder()
        .referer(false)
        .http2_initial_connection_window_size(MAX_HTTP2_WINDOW)
        .build()
        .map_err(|source| invalid(format!("creating HTTP client: {source}")))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

async fn download_http(
    parsed: reqwest::Url,
    display_url: &str,
    request: &DownloadRequest<'_>,
    destination_parent: &Path,
    lease: Option<&ExecutionPermit>,
    limits: RemoteIoLimits,
) -> Result<(Arc<DownloadedArchive>, String, Option<u64>)> {
    let client = http_client()?;
    let origin = parsed.clone();
    let mut http = client.get(parsed);
    for (name, value) in request.request_headers {
        http = http.header(name, value);
    }
    if let Some(reference) = request.authorization_env {
        let value =
            authorization_value(reference).ok_or_else(|| Error::DownloadAuthorizationMissing {
                name: authorization_variable(reference).to_string(),
            })?;
        http = http.header(reqwest::header::AUTHORIZATION, value);
    }
    // Retries share the deadline, and each starts with a fresh archive and hash.
    // A cancelled blocking write retains its archive, staging, and lease.
    let deadline = tokio::time::Instant::now() + limits.artifact_download_timeout;
    let download = async {
        let mut attempt = 1;
        loop {
            match download_http_attempt(
                &origin,
                http.try_clone().expect("GET download request is cloneable"),
                display_url,
                request,
                destination_parent,
                lease,
                limits,
            )
            .await
            {
                Err(Error::ExecutorStalled { .. }) if attempt < 3 => {
                    tracing::warn!(
                        destination = request.destination.as_str(),
                        attempt,
                        "retrying stalled artifact download"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(250 * attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    };
    tokio::time::timeout_at(deadline, download)
        .await
        .map_err(|_| Error::Timeout(limits.artifact_download_timeout))?
}

async fn download_http_attempt(
    origin: &reqwest::Url,
    http: reqwest::RequestBuilder,
    display_url: &str,
    request: &DownloadRequest<'_>,
    destination_parent: &Path,
    lease: Option<&ExecutionPermit>,
    limits: RemoteIoLimits,
) -> Result<(Arc<DownloadedArchive>, String, Option<u64>)> {
    let response =
        tokio::time::timeout(limits.stall_timeout, super::origin_gate::send(origin, http))
            .await
            .map_err(|_| download_stalled(limits, "response headers"))?
            .map_err(|source| {
                invalid(format!(
                    "requesting `{display_url}`: {}",
                    source.without_url()
                ))
            })?
            .error_for_status()
            .map_err(|source| {
                invalid(format!(
                    "requesting `{display_url}`: {}",
                    source.without_url()
                ))
            })?;
    let declared = response.content_length();
    check_download_size(declared.unwrap_or(0), limits)?;
    let archive = new_archive(lease, destination_parent, request, declared, limits).await?;
    let archive_label = archive.file.path().display().to_string();
    let mut digest = IntegrityHasher::new(request.integrity.algorithm);
    let mut stream = response.bytes_stream();
    let mut size = 0_u64;
    while let Some(chunk) = tokio::time::timeout(limits.stall_timeout, stream.next())
        .await
        .map_err(|_| download_stalled(limits, "response body"))?
    {
        let chunk = chunk.map_err(|source| {
            invalid(format!("reading `{display_url}`: {}", source.without_url()))
        })?;
        size = size.saturating_add(chunk.len() as u64);
        check_download_size(size, limits)?;
        // The staging reservation covers the declared length only.
        if declared.is_some_and(|declared| size > declared) {
            return Err(invalid(format!(
                "`{display_url}` sent more bytes than it declared"
            )));
        }
        digest.update(&chunk);
        write_archive_chunk(lease, Arc::clone(&archive), &archive_label, chunk).await?;
    }
    Ok((archive, digest.finish(), declared))
}

/// Copy a host file named by a `file://` mirror into a private archive,
/// hashing it on the way. Its length is known up front, so it reserves
/// staging the same way a download that declares its length does.
async fn copy_host_file(
    source: &Path,
    algorithm: IntegrityAlgorithm,
    destination_parent: &Path,
    lease: Option<&ExecutionPermit>,
    limits: RemoteIoLimits,
) -> Result<(Arc<DownloadedArchive>, String, Option<u64>)> {
    let metadata =
        std::fs::metadata(source).map_err(|source_error| file_error(source, source_error))?;
    if !metadata.is_file() {
        return Err(invalid("file mirror must be a regular file"));
    }
    let length = metadata.len();
    check_download_size(length, limits)?;
    let staging = match lease {
        Some(lease) => Some(
            lease
                .acquire_staging(download_staging_bytes(Some(length), limits))
                .await?,
        ),
        None => None,
    };
    let source = source.to_path_buf();
    let parent = destination_parent.to_path_buf();
    let (archive, digest) = file_step(
        lease,
        "download",
        &source.display().to_string(),
        move || {
            let file = tempfile::NamedTempFile::new_in(parent)?;
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.custom_flags(libc::O_NONBLOCK);
            }
            let opened = options.open(&source)?;
            if !opened.metadata()?.is_file() {
                return Err(std::io::Error::other("file mirror must be a regular file"));
            }
            let mut reader = std::io::Read::take(opened, length);
            let mut digest = IntegrityHasher::new(algorithm);
            let mut buffer = vec![0_u8; 64 * 1024];
            loop {
                let read = std::io::Read::read(&mut reader, &mut buffer)?;
                if read == 0 {
                    break;
                }
                digest.update(&buffer[..read]);
                file.as_file().write_all(&buffer[..read])?;
            }
            Ok((
                DownloadedArchive {
                    file,
                    _staging: staging,
                },
                digest.finish(),
            ))
        },
    )
    .await?;
    Ok((Arc::new(archive), digest, Some(length)))
}

async fn new_archive(
    lease: Option<&ExecutionPermit>,
    destination_parent: &Path,
    request: &DownloadRequest<'_>,
    declared: Option<u64>,
    limits: RemoteIoLimits,
) -> Result<Arc<DownloadedArchive>> {
    let staging = match lease {
        Some(lease) => Some(
            lease
                .acquire_staging(download_staging_bytes(declared, limits))
                .await?,
        ),
        None => None,
    };
    let archive_parent = destination_parent.to_path_buf();
    // Created on the blocking pool with its staging, so the two are never
    // apart.
    Ok(Arc::new(
        file_step(lease, "download", request.destination.as_str(), move || {
            Ok(DownloadedArchive {
                file: tempfile::NamedTempFile::new_in(archive_parent)?,
                _staging: staging,
            })
        })
        .await?,
    ))
}

/// Streaming hash in the algorithm a pin names, finished as lowercase hex.
pub(super) enum IntegrityHasher {
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Blake3(Box<blake3::Hasher>),
}

impl IntegrityHasher {
    pub(super) fn new(algorithm: IntegrityAlgorithm) -> Self {
        match algorithm {
            IntegrityAlgorithm::Sha1 => Self::Sha1(sha1::Digest::new()),
            IntegrityAlgorithm::Sha256 => Self::Sha256(sha2::Digest::new()),
            IntegrityAlgorithm::Sha384 => Self::Sha384(sha2::Digest::new()),
            IntegrityAlgorithm::Sha512 => Self::Sha512(sha2::Digest::new()),
            IntegrityAlgorithm::Blake3 => Self::Blake3(Box::new(blake3::Hasher::new())),
        }
    }

    pub(super) fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(hasher) => sha1::Digest::update(hasher, bytes),
            Self::Sha256(hasher) => sha2::Digest::update(hasher, bytes),
            Self::Sha384(hasher) => sha2::Digest::update(hasher, bytes),
            Self::Sha512(hasher) => sha2::Digest::update(hasher, bytes),
            Self::Blake3(hasher) => {
                hasher.update(bytes);
            }
        }
    }

    pub(super) fn finish(self) -> String {
        match self {
            Self::Sha1(hasher) => hex::encode(&sha1::Digest::finalize(hasher)[..]),
            Self::Sha256(hasher) => hex::encode(&sha2::Digest::finalize(hasher)[..]),
            Self::Sha384(hasher) => hex::encode(&sha2::Digest::finalize(hasher)[..]),
            Self::Sha512(hasher) => hex::encode(&sha2::Digest::finalize(hasher)[..]),
            Self::Blake3(hasher) => hasher.finalize().to_hex().to_string(),
        }
    }
}

fn invalid(reason: impl Into<String>) -> Error {
    Error::InvalidDownloadAndExtract {
        reason: reason.into(),
    }
}

fn file_error(path: &Path, source: std::io::Error) -> Error {
    Error::FileAction {
        action: "download",
        path: path.display().to_string(),
        source,
    }
}

fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|source| file_error(path, source))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub(super) async fn extract_local_zip(
    source: &WorkspacePath,
    destination: &WorkspacePath,
    workspace_root: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let action = "extract_zip";
    let root = workspace_root.to_path_buf();
    let source_path = source.clone();
    let destination_path = destination.clone();
    let (archive, output, parent, size) = file_step(lease, action, source.as_str(), move || {
        let root = root.canonicalize()?;
        check_local_zip_paths(&root, &source_path, &destination_path)?;
        let archive = source_path.resolve(&root);
        let output = destination_path.resolve(&root);
        let parent = output
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(invalid_zip_paths)?;
        let archive = std::fs::File::open(archive)?;
        let metadata = archive.metadata()?;
        if !metadata.is_file() {
            return Err(invalid_zip_paths());
        }
        let size = metadata.len();
        Ok((archive, output, parent, size))
    })
    .await?;
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    check_download_size(size, limits)?;
    let expansion = expansion_bound(Some(size), limits);
    let staging = match lease {
        Some(lease) => Some(lease.acquire_staging(expansion).await?),
        None => None,
    };
    let root = workspace_root.to_path_buf();
    let source = source.clone();
    let destination_path = destination.clone();
    spawn_admitted(lease, move || {
        let _staging = staging;
        let validate = || super::validate_local_zip_paths(&root, &source, &destination_path);
        validate()?;
        publish_zip(&output, &parent, action, |staged| {
            unpack_zip_archive(archive, staged, 0, limits, expansion)?;
            validate()
        })
    })
    .await
    .map_err(|source| Error::FileAction {
        action,
        path: destination.as_str().to_string(),
        source: std::io::Error::other(source.to_string()),
    })?
}

fn invalid_zip_paths() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "extract_zip requires disjoint workspace paths without symbolic links",
    )
}

pub(crate) fn check_local_zip_paths(
    root: &Path,
    source: &WorkspacePath,
    destination: &WorkspacePath,
) -> std::io::Result<()> {
    let source = source.resolve(root);
    let destination = destination.resolve(root);
    if source.starts_with(&destination) || destination.starts_with(&source) {
        return Err(invalid_zip_paths());
    }
    let validate = |path: &Path| {
        let ancestors: Vec<PathBuf> = path
            .ancestors()
            .take_while(|part| *part != root)
            .map(Path::to_path_buf)
            .collect();
        for ancestor in ancestors.iter().rev() {
            match ancestor.symlink_metadata() {
                Ok(metadata) if !metadata.file_type().is_symlink() => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error),
                Ok(_) => return Err(invalid_zip_paths()),
            }
        }
        Ok(())
    };
    validate(&source)?;
    let source_exists = match source.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => return Err(invalid_zip_paths()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    validate(&destination)?;
    match destination.canonicalize() {
        Ok(existing) if source_exists && source.canonicalize()?.starts_with(&existing) => {
            Err(invalid_zip_paths())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn publish_zip(
    destination: &Path,
    parent: &Path,
    action: &'static str,
    unpack: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let io_error = |source| Error::FileAction {
        action,
        path: destination.display().to_string(),
        source,
    };
    std::fs::create_dir_all(parent).map_err(io_error)?;
    let staging = tempfile::Builder::new()
        .prefix(".struo-extract-")
        .tempdir_in(parent)
        .map_err(io_error)?;
    let staged_output = staging.path().join("output");
    unpack(&staged_output)?;
    remove_path_blocking(destination).map_err(io_error)?;
    std::fs::rename(staged_output, destination).map_err(io_error)
}

/// A downloaded archive and the staging reserved for it and its extracted
/// copy. Every blocking write and the extraction own a clone, so the file is
/// deleted and the reservation released only after the last task touching
/// it stops, extraction and publication included; on Windows an open handle
/// would otherwise keep the delete from succeeding.
struct DownloadedArchive {
    file: tempfile::NamedTempFile,
    _staging: Option<StagingPermit>,
}

/// The most bytes extraction may write for a download that declared
/// `declared` bytes on the wire: `max_archive_expansion_ratio` times that,
/// capped by the archive limit. A download that declares no length may
/// expand to the whole archive limit.
pub(super) fn expansion_bound(declared: Option<u64>, limits: RemoteIoLimits) -> u64 {
    declared.map_or(limits.max_archive_bytes, |declared| {
        declared
            .saturating_mul(limits.max_archive_expansion_ratio)
            .min(limits.max_archive_bytes)
    })
}

/// Staging one download needs, reserved in a single all-or-nothing request
/// before anything is written, so the download never waits for a second
/// permit while it holds the first: the archive (its declared length, or the
/// archive limit when it declares none) plus its [`expansion_bound`].
/// Downloads that declare their length reserve in proportion to it and run
/// side by side. With the default limits a download that declares none
/// reserves the whole staging pool, so such downloads run one at a time. A
/// staging limit below this sum fails the download instead of starting it.
fn download_staging_bytes(declared: Option<u64>, limits: RemoteIoLimits) -> u64 {
    declared
        .unwrap_or(limits.max_archive_bytes)
        .saturating_add(expansion_bound(declared, limits))
}

/// Append `chunk` to the archive on the blocking pool. The write owns a
/// clone of the archive, its staging, and the lease, so cancelling the
/// caller releases none of them while the write is queued or running.
async fn write_archive_chunk(
    lease: Option<&ExecutionPermit>,
    archive: Arc<DownloadedArchive>,
    label: &str,
    chunk: impl AsRef<[u8]> + Send + 'static,
) -> Result<()> {
    file_step(lease, "download_and_extract", label, move || {
        archive.file.as_file().write_all(chunk.as_ref())
    })
    .await
}

fn check_download_size(size: u64, limits: RemoteIoLimits) -> Result<()> {
    if size > limits.max_archive_bytes {
        Err(Error::ExecutorResourceLimit {
            executor: Executor::Local.name().to_string(),
            resource: "download bytes",
            limit: limits.max_archive_bytes,
        })
    } else {
        Ok(())
    }
}

fn download_stalled(limits: RemoteIoLimits, phase: &'static str) -> Error {
    tracing::debug!(phase, timeout = ?limits.stall_timeout, "artifact download stalled");
    Error::ExecutorStalled {
        executor: Executor::Local.name().to_string(),
        phase: "download",
        timeout: limits.stall_timeout,
    }
}

/// `url` without user-info, query, or fragment, which can carry credentials
/// the caller owns and must not reach errors or logs.
pub(super) fn redacted_url(url: &reqwest::Url) -> String {
    let mut redacted = url.clone();
    let _ = redacted.set_username("");
    let _ = redacted.set_password(None);
    if redacted.query().is_some() {
        redacted.set_query(Some("redacted"));
    }
    redacted.set_fragment(None);
    redacted.to_string()
}

/// Extract the archive at `archive_path` into `destination`, writing at
/// most `expansion` bytes of file contents.
pub(super) fn extract_zip_archive(
    archive_path: &Path,
    destination: &Path,
    strip_components: u32,
    limits: RemoteIoLimits,
    expansion: u64,
) -> Result<()> {
    let archive_file =
        std::fs::File::open(archive_path).map_err(|source| file_error(archive_path, source))?;
    unpack_zip_archive(
        archive_file,
        destination,
        strip_components,
        limits,
        expansion,
    )
}

fn unpack_zip_archive(
    archive_file: std::fs::File,
    destination: &Path,
    strip_components: u32,
    limits: RemoteIoLimits,
    expansion: u64,
) -> Result<()> {
    std::fs::create_dir_all(destination).map_err(|source| Error::FileAction {
        action: "extract_zip",
        path: destination.display().to_string(),
        source,
    })?;
    let mut archive = zip_preflight::open(archive_file, limits)?;
    if archive.len() > limits.max_archive_entries {
        return Err(Error::ExecutorResourceLimit {
            executor: Executor::Local.name().to_string(),
            resource: "archive entries",
            limit: u64::try_from(limits.max_archive_entries).unwrap_or(u64::MAX),
        });
    }
    let expanded_too_far = || Error::ExecutorResourceLimit {
        executor: Executor::Local.name().to_string(),
        resource: "extracted bytes",
        limit: expansion,
    };
    let mut remaining = expansion;
    for index in 0..archive.len() {
        let mut entry =
            archive
                .by_index(index)
                .map_err(|source| Error::InvalidDownloadAndExtract {
                    reason: format!("reading ZIP entry {index}: {source}"),
                })?;
        let name = entry
            .name()
            .map_err(|source| Error::InvalidDownloadAndExtract {
                reason: format!("reading ZIP entry {index} name: {source}"),
            })?
            .into_owned();
        let Some(relative) = entry.enclosed_name() else {
            return Err(Error::InvalidDownloadAndExtract {
                reason: format!("ZIP entry `{name}` escapes the destination"),
            });
        };
        if relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(Error::InvalidDownloadAndExtract {
                reason: format!("ZIP entry `{name}` escapes the destination"),
            });
        }
        let Some(relative) = strip_leading(&relative, strip_components) else {
            continue;
        };
        let output = destination.join(&relative);
        let unix_mode = entry.unix_mode().unwrap_or(0);
        let file_type = unix_mode & 0o170_000;
        if file_type != 0
            && file_type != 0o100_000
            && file_type != 0o040_000
            && file_type != 0o120_000
        {
            return Err(Error::InvalidDownloadAndExtract {
                reason: format!("ZIP entry `{name}` has an unsupported file type"),
            });
        }
        if traverses_extracted_symlink(destination, &relative) {
            return Err(Error::InvalidDownloadAndExtract {
                reason: format!("ZIP entry `{name}` is written through a symbolic link"),
            });
        }
        if file_type == 0o120_000 {
            let mut target = String::new();
            let mut bounded = std::io::Read::take(&mut entry, limits.max_metadata_bytes);
            std::io::Read::read_to_string(&mut bounded, &mut target).map_err(|source| {
                Error::InvalidDownloadAndExtract {
                    reason: format!("reading ZIP symbolic link `{name}`: {source}"),
                }
            })?;
            extract_zip_symlink(&relative, Path::new(&target), &output).map_err(|reason| {
                Error::InvalidDownloadAndExtract {
                    reason: format!("ZIP entry `{name}` {reason}"),
                }
            })?;
            continue;
        }
        if entry.is_dir() {
            std::fs::create_dir_all(&output).map_err(|source| Error::FileAction {
                action: "download",
                path: output.display().to_string(),
                source,
            })?;
            continue;
        }
        // Refuse an entry that declares more than is left before creating
        // its file; `extract_bounded_file` never writes past the bound for
        // one that lies.
        if entry.size() > remaining {
            return Err(expanded_too_far());
        }
        let written = extract_bounded_file(&mut entry, &name, &output, unix_mode, remaining)?
            .ok_or_else(expanded_too_far)?;
        remaining -= written;
    }
    Ok(())
}

/// `path` without its first `count` components, or `None` when nothing is
/// left, like `tar --strip-components`.
fn strip_leading(path: &Path, count: u32) -> Option<std::path::PathBuf> {
    let rest: std::path::PathBuf = path
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .skip(count as usize)
        .collect();
    (!rest.as_os_str().is_empty()).then_some(rest)
}

pub(super) fn extract_archive_contents(
    archive: &Path,
    format: ExtractFormat,
    destination: &Path,
    strip_components: u32,
    limits: RemoteIoLimits,
    expansion: u64,
) -> Result<()> {
    match format {
        ExtractFormat::NarXz | ExtractFormat::Nar if strip_components != 0 => {
            Err(invalid("NAR cannot strip components"))
        }
        ExtractFormat::NarXz | ExtractFormat::Nar => {
            nar::extract(archive, destination, limits, expansion, None)
        }
        ExtractFormat::Zip => {
            extract_zip_archive(archive, destination, strip_components, limits, expansion)
        }
        ExtractFormat::Tar
        | ExtractFormat::TarGz
        | ExtractFormat::TarXz
        | ExtractFormat::TarZst => extract_tar_archive(
            archive,
            format,
            destination,
            strip_components,
            limits,
            expansion,
        ),
    }
}

/// The uncompressed bytes of a tar archive.
fn open_tar(
    path: &Path,
    format: ExtractFormat,
    limits: RemoteIoLimits,
) -> Result<Box<dyn std::io::Read>> {
    let file = std::fs::File::open(path).map_err(|source| file_error(path, source))?;
    let file = std::io::BufReader::new(file);
    Ok(match format {
        ExtractFormat::TarGz => Box::new(flate2::read::MultiGzDecoder::new(file)),
        ExtractFormat::TarXz | ExtractFormat::TarZst => nar::decompress(file, limits)
            .map_err(|source| invalid(format!("opening tar archive: {source}")))?,
        _ => Box::new(file),
    })
}

/// Extract a tar, optionally compressed, into `destination`, writing at
/// most `expansion` bytes of file contents.
///
/// A preflight bounds metadata before the decoder buffers extension headers.
/// Hard links are skipped; symbolic
/// links must stay inside the destination. File modes are normalized to
/// 0755 when any execute bit is set and 0644 otherwise, so the tree's digest
/// does not depend on the packer's umask.
#[allow(clippy::too_many_lines)]
pub(super) fn extract_tar_archive(
    archive_path: &Path,
    format: ExtractFormat,
    destination: &Path,
    strip_components: u32,
    limits: RemoteIoLimits,
    expansion: u64,
) -> Result<()> {
    std::fs::create_dir_all(destination).map_err(|source| file_error(destination, source))?;
    let open = || open_tar(archive_path, format, limits);
    tar_preflight::check(open()?, limits, expansion)
        .map_err(|source| invalid(format!("checking tar archive: {source}")))?;
    let stream_bound = expansion
        .saturating_add(limits.max_metadata_bytes)
        .saturating_add(512);
    let (reader, _) = zip_preflight::BudgetedReader::new(open()?, stream_bound);
    let mut archive = tar::Archive::new(reader);
    let expanded_too_far = || Error::ExecutorResourceLimit {
        executor: Executor::Local.name().to_string(),
        resource: "extracted bytes",
        limit: expansion,
    };
    let entries = archive
        .entries()
        .map_err(|source| invalid(format!("reading tar archive: {source}")))?;
    let mut remaining = expansion;
    let mut long_name = None;
    for (index, entry) in entries.enumerate() {
        if index >= limits.max_archive_entries {
            return Err(Error::ExecutorResourceLimit {
                executor: Executor::Local.name().to_string(),
                resource: "archive entries",
                limit: u64::try_from(limits.max_archive_entries).unwrap_or(u64::MAX),
            });
        }
        let mut entry = entry.map_err(|source| {
            invalid(format!(
                "reading tar entry {index}: {source} (the archive may exceed {stream_bound} extracted bytes)"
            ))
        })?;
        let name = tar_preflight::entry_name(&entry)
            .map_err(|source| invalid(format!("reading tar entry {index}: {source}")))?;
        let kind = entry.header().entry_type();
        // Some writers mix a ustar magic with version `0 `, so tar exposes
        // the bounded GNU name record instead of applying it to the next file.
        if kind.is_gnu_longname() && &entry.header().as_bytes()[257..265] == b"ustar\x000 " {
            if long_name.is_some() || entry.size() > tar_preflight::MAX_PATH_BYTES {
                return Err(invalid("duplicate or oversized tar long name"));
            }
            let mut value = String::new();
            std::io::Read::read_to_string(&mut entry, &mut value)
                .map_err(|source| invalid(format!("reading tar long name: {source}")))?;
            let value = value.strip_suffix('\0').unwrap_or(&value);
            if value.is_empty() || value.contains('\0') {
                return Err(invalid("invalid tar long name"));
            }
            long_name = Some(PathBuf::from(value));
            continue;
        }
        if long_name.is_some() && !(kind.is_file() || kind.is_dir()) {
            return Err(invalid("expected a file or directory after tar long name"));
        }
        if kind.is_pax_global_extensions() || kind.is_hard_link() {
            continue;
        }
        let path = match long_name.take() {
            Some(path) => path,
            None => entry
                .path()
                .map_err(|source| {
                    invalid(format!("tar entry `{name}` has an invalid path: {source}"))
                })?
                .into_owned(),
        };
        if path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(invalid(format!(
                "tar entry `{name}` escapes the destination"
            )));
        }
        let Some(relative) = strip_leading(&path, strip_components) else {
            continue;
        };
        if traverses_extracted_symlink(destination, &relative) {
            return Err(invalid(format!(
                "tar entry `{name}` is written through a symbolic link"
            )));
        }
        let output = destination.join(&relative);
        if kind.is_dir() {
            std::fs::create_dir_all(&output).map_err(|source| file_error(&output, source))?;
            continue;
        }
        if kind.is_symlink() {
            let target = entry
                .link_name()
                .map_err(|source| invalid(format!("tar entry `{name}`: {source}")))?
                .ok_or_else(|| invalid(format!("tar symbolic link `{name}` has no target")))?
                .into_owned();
            extract_zip_symlink(&relative, &target, &output)
                .map_err(|reason| invalid(format!("tar entry `{name}` {reason}")))?;
            continue;
        }
        if !(kind.is_file() || kind.is_contiguous()) {
            return Err(invalid(format!(
                "tar entry `{name}` has an unsupported type"
            )));
        }
        if entry.size() > remaining {
            return Err(expanded_too_far());
        }
        let executable = entry.header().mode().unwrap_or(0) & 0o111 != 0;
        let mode = if executable { 0o100_755 } else { 0o100_644 };
        let written = extract_bounded_file(&mut entry, &name, &output, mode, remaining)?
            .ok_or_else(expanded_too_far)?;
        remaining -= written;
    }
    if long_name.is_some() {
        return Err(invalid("missing entry after tar long name"));
    }
    Ok(())
}

/// Extract one entry, writing at most `remaining` bytes. Returns `None` when
/// the entry holds more than that.
fn extract_bounded_file(
    entry: &mut impl std::io::Read,
    name: &str,
    output: &Path,
    unix_mode: u32,
    remaining: u64,
) -> Result<Option<u64>> {
    let written = extract_zip_file(
        &mut std::io::Read::take(&mut *entry, remaining),
        name,
        output,
        unix_mode,
    )?;
    let mut probe = [0_u8; 1];
    let more = entry.read(&mut probe).map_err(|source| Error::FileAction {
        action: "download",
        path: output.display().to_string(),
        source,
    })?;
    Ok((more == 0).then_some(written))
}

fn extract_zip_file(
    entry: &mut impl std::io::Read,
    name: &str,
    output: &Path,
    unix_mode: u32,
) -> Result<u64> {
    let parent = output
        .parent()
        .ok_or_else(|| Error::InvalidDownloadAndExtract {
            reason: format!("ZIP entry `{name}` has no parent directory"),
        })?;
    std::fs::create_dir_all(parent).map_err(|source| Error::FileAction {
        action: "download",
        path: parent.display().to_string(),
        source,
    })?;
    let mut output_file = std::fs::File::create(output).map_err(|source| Error::FileAction {
        action: "download",
        path: output.display().to_string(),
        source,
    })?;
    let written = std::io::copy(entry, &mut output_file).map_err(|source| Error::FileAction {
        action: "download",
        path: output.display().to_string(),
        source,
    })?;
    #[cfg(unix)]
    if unix_mode != 0 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(output, std::fs::Permissions::from_mode(unix_mode & 0o777))
            .map_err(|source| Error::FileAction {
                action: "download",
                path: output.display().to_string(),
                source,
            })?;
    }
    #[cfg(not(unix))]
    let _ = unix_mode;
    Ok(written)
}

/// Whether `relative`, or any directory above it, is a symbolic link that an
/// earlier entry of the same archive extracted under `destination`.
fn traverses_extracted_symlink(destination: &Path, relative: &Path) -> bool {
    let mut current = destination.to_path_buf();
    relative.components().any(|component| {
        current.push(component);
        std::fs::symlink_metadata(&current).is_ok_and(|metadata| metadata.file_type().is_symlink())
    })
}

/// Creates the symbolic link an archive stores at `relative`, such as the
/// `Versions/Current` links inside a macOS framework. The target must be
/// relative and stay inside the destination. `..` is accepted only before the
/// first named component, so it climbs real directories rather than out of a
/// directory reached through another link.
fn extract_zip_symlink(
    relative: &Path,
    target: &Path,
    output: &Path,
) -> std::result::Result<(), String> {
    let mut depth = relative.components().count().saturating_sub(1);
    let mut descended = false;
    for component in target.components() {
        match component {
            Component::Normal(_) => descended = true,
            Component::CurDir => {}
            Component::ParentDir if !descended && depth > 0 => depth -= 1,
            _ => {
                return Err(format!(
                    "links to `{}` outside the destination",
                    target.display()
                ));
            }
        }
    }
    let parent = output
        .parent()
        .ok_or_else(|| "has no parent directory".to_string())?;
    std::fs::create_dir_all(parent).map_err(|source| source.to_string())?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, output).map_err(|source| source.to_string())
    }
    #[cfg(not(unix))]
    {
        Err("is a symbolic link, which this platform cannot extract".to_string())
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::redacted_url;

    #[test]
    fn download_urls_drop_credentials_before_reaching_errors() {
        let url = reqwest::Url::parse(
            "https://user:secret@example.com/archive.zip?X-Amz-Signature=abc&token=t#frag",
        )
        .unwrap();
        let redacted = redacted_url(&url);
        assert_eq!(redacted, "https://example.com/archive.zip?redacted");
        for secret in ["user", "secret", "abc", "token", "frag"] {
            assert!(!redacted.contains(secret), "{redacted} leaks {secret}");
        }
    }

    #[test]
    fn download_urls_without_credentials_are_unchanged() {
        let url = reqwest::Url::parse("https://example.com/a/b.zip").unwrap();
        assert_eq!(redacted_url(&url), "https://example.com/a/b.zip");
    }
}
