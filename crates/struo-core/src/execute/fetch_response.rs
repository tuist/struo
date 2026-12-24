mod http_policy;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod path_tests;
mod paths;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod tests;
mod transfer;

pub(super) use paths::validate_workspace;

/// Checks request headers that another network action declares.
pub(super) fn validate_request_headers(
    request: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    transfer::validate_headers(request, &[])
}

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::executor::staging::StagingPermit;
use crate::{Action, Error, ExecutionPermit, Integrity, RemoteIoLimits, Result};

use super::download::IntegrityHasher;
use super::{file_step, spawn_admitted};

struct StagedResponse {
    directory: tempfile::TempDir,
    /// Publication closes the body, because Windows cannot rename a directory
    /// that holds an open file.
    body: Mutex<Option<std::fs::File>>,
    _staging: Option<StagingPermit>,
}

impl StagedResponse {
    fn with_body<T>(
        &self,
        work: impl FnOnce(&std::fs::File) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        let body = self.body.lock().expect("response body lock poisoned");
        work(
            body.as_ref()
                .ok_or_else(|| std::io::Error::other("response body is closed"))?,
        )
    }

    fn close_body(&self) {
        self.body
            .lock()
            .expect("response body lock poisoned")
            .take();
    }
}

pub(super) fn validate_request(action: &Action) -> Result<Option<&str>> {
    let Action::FetchResponse {
        url,
        git_revision,
        git_object_prefix,
        allow_not_found,
        capture_errors,
        follow_redirects,
        integrity,
        record_sha256,
        authorization_env,
        request_headers,
        response_headers,
        ..
    } = action
    else {
        return Err(failed("expected fetch_response action"));
    };
    transfer::validate_headers(request_headers, response_headers)?;
    let source = url.strip_prefix("git+");
    if *git_object_prefix && git_revision.is_none() {
        return Err(failed("git_object_prefix requires git_revision"));
    }
    if let Some(revision) = git_revision {
        if source.is_none() {
            return Err(failed("git_revision requires a git+ source"));
        }
        super::git::validate_revision_expression(revision)?;
        if *git_object_prefix {
            super::git::object_prefix_parts(revision)?;
        }
    }
    if !(url.starts_with("http://")
        || url.starts_with("https://")
        || request_headers.is_empty() && response_headers.is_empty())
    {
        return Err(failed("HTTP headers require an HTTP(S) source"));
    }
    if let Some(source) = source {
        super::git::validate_repository_url(source)?;
        if *capture_errors || *follow_redirects {
            return Err(failed(
                "HTTP response policy is not supported for Git observations",
            ));
        }
        if *allow_not_found || integrity.is_some() || *record_sha256 || authorization_env.is_some()
        {
            return Err(failed("Git reference observations do not support allow_not_found, integrity, record_sha256 or authorization_env"));
        }
    }
    Ok(source)
}

fn validate_source<'a>(
    action: &'a Action,
    workspace: &Path,
) -> Result<(Option<&'a str>, reqwest::Url, Option<std::path::PathBuf>)> {
    action.validate_execution_policy()?;
    let Action::FetchResponse {
        url,
        destination,
        trust_identity,
        refresh_identity,
        max_bytes,
        integrity,
        authorization_env,
        ..
    } = action
    else {
        return Err(failed("expected fetch_response action"));
    };
    validate_workspace(url, destination, workspace)?;
    for (field, value) in [
        ("trust_identity", trust_identity),
        ("refresh_identity", refresh_identity),
    ] {
        if value.trim().is_empty() {
            return Err(failed(format!("{field} must not be empty")));
        }
    }
    if *max_bytes == 0 {
        return Err(failed("max_bytes must be positive"));
    }
    if authorization_env
        .as_ref()
        .is_some_and(|name| name.trim().is_empty())
    {
        return Err(failed("authorization_env must not be empty"));
    }
    if let Some(pin) = integrity {
        let normalized = Integrity::new(pin.algorithm.name(), &pin.hex).map_err(failed)?;
        if normalized != *pin {
            return Err(failed("integrity must use canonical lowercase hex"));
        }
    }
    let git_source = validate_request(action)?;
    let parsed =
        reqwest::Url::parse(git_source.unwrap_or(url)).map_err(|_| failed("invalid source URL"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return Err(failed(
            "source URL must not contain user-info or a fragment",
        ));
    }
    if !matches!(parsed.scheme(), "http" | "https" | "file") {
        return Err(failed(
            "source must use HTTP, HTTPS, or an absolute file URL",
        ));
    }
    let source_file = if parsed.scheme() == "file" {
        if parsed.query().is_some() || parsed.host_str().is_some_and(|host| host != "localhost") {
            return Err(failed("file URL must be local and have no query"));
        }
        let path = parsed
            .to_file_path()
            .map_err(|()| failed("file URL must be absolute"))?;
        if !path.is_absolute() {
            return Err(failed("file URL must be absolute"));
        }
        Some(path)
    } else {
        None
    };
    Ok((git_source, parsed, source_file))
}

#[allow(clippy::too_many_lines)]
pub(super) async fn fetch_response(
    action: &Action,
    workspace: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let (git_source, parsed, source_file) = validate_source(action, workspace)?;
    let Action::FetchResponse {
        destination,
        git_revision,
        git_object_prefix,
        max_bytes,
        allow_not_found,
        capture_errors,
        follow_redirects,
        integrity,
        record_sha256,
        authorization_env,
        request_headers,
        response_headers,
        ..
    } = action
    else {
        unreachable!("validated fetch_response action")
    };
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    let bound = (*max_bytes).min(if *record_sha256 {
        limits.max_archive_bytes
    } else {
        limits.max_response_bytes
    });
    let absolute = destination.resolve(workspace);
    let parent = absolute
        .parent()
        .ok_or_else(|| failed("destination has no parent"))?
        .to_path_buf();
    let metadata_bound = if response_headers.is_empty() {
        256
    } else {
        transfer::MAX_HEADER_BYTES as u64 + 256
    };
    let staged = stage_response(
        destination.as_str(),
        parent.clone(),
        if git_revision.is_some() {
            limits.max_staging_bytes
        } else {
            bound.saturating_add(metadata_bound)
        },
        lease,
    )
    .await?;
    let deadline = tokio::time::Instant::now() + limits.artifact_download_timeout;
    let capture_http = *capture_errors && git_source.is_none() && source_file.is_none();
    let transfer = async {
        if let Some(source) = git_source {
            super::git::reference_response(
                source,
                git_revision.as_deref(),
                *git_object_prefix,
                staged
                    .with_body(std::fs::File::try_clone)
                    .map_err(|e| failed(e.to_string()))?,
                bound,
                &parent,
                lease.cloned(),
                staged.clone(),
            )
            .await?;
            return Ok(http_policy::Response::local(true));
        }
        match source_file {
            Some(path) => transfer::file(
                path,
                Arc::clone(&staged),
                bound,
                *allow_not_found,
                integrity.as_ref(),
                deadline,
                lease,
            )
            .await
            .map(http_policy::Response::local),
            None => {
                transfer::http(
                    parsed,
                    Arc::clone(&staged),
                    bound,
                    *allow_not_found,
                    *capture_errors,
                    *follow_redirects,
                    integrity.as_ref(),
                    authorization_env.as_deref(),
                    request_headers,
                    response_headers,
                    deadline,
                    limits,
                    lease,
                )
                .await
            }
        }
    };
    let response = if capture_http {
        transfer.await?
    } else {
        tokio::time::timeout_at(deadline, transfer)
            .await
            .map_err(|_| Error::Timeout(limits.artifact_download_timeout))??
    };
    let deadline = if response.error_kind == Some("timeout") {
        tokio::time::Instant::now() + limits.stall_timeout
    } else {
        deadline
    };
    let staged = Arc::clone(&staged);
    let label = destination.as_str().to_string();
    let retain_headers = !response_headers.is_empty();
    let record_sha256 = *record_sha256;
    spawn_admitted(lease, move || {
        publish_response(
            &staged,
            response,
            (retain_headers, record_sha256),
            (&label, &absolute),
            deadline,
            limits,
        )
    })
    .await
    .map_err(|_| failed("response publication task failed"))?
}

async fn stage_response(
    label: &str,
    parent: std::path::PathBuf,
    staging_bytes: u64,
    lease: Option<&ExecutionPermit>,
) -> Result<Arc<StagedResponse>> {
    let staging = match lease {
        Some(lease) => Some(lease.acquire_staging(staging_bytes).await?),
        None => None,
    };
    Ok(Arc::new(
        file_step(lease, "fetch_response", label, move || {
            std::fs::create_dir_all(&parent)?;
            let directory = tempfile::Builder::new()
                .prefix(".struo-response-")
                .tempdir_in(parent)?;
            let body = std::fs::File::create(directory.path().join("body"))?;
            Ok(StagedResponse {
                directory,
                body: Mutex::new(Some(body)),
                _staging: staging,
            })
        })
        .await?,
    ))
}

fn publish_response(
    staged: &StagedResponse,
    response: http_policy::Response,
    (retain_headers, record_sha256): (bool, bool),
    (label, absolute): (&str, &Path),
    deadline: tokio::time::Instant,
    limits: RemoteIoLimits,
) -> Result<()> {
    let status = if response.error_kind.is_some() {
        "error"
    } else if response.found {
        "found"
    } else {
        "not_found"
    };
    if !response.found {
        staged
            .with_body(|body| body.set_len(0))
            .map_err(|_| failed("clearing response body failed"))?;
    }
    let mut metadata = serde_json::json!({ "version": 1, "status": status });
    if let Some(status) = response.http_status {
        metadata["http_status"] = status.into();
    }
    if let Some(kind) = response.error_kind {
        metadata["error_kind"] = kind.into();
    }
    if retain_headers {
        metadata["headers"] =
            serde_json::to_value(response.headers).expect("headers are serializable");
    }
    if record_sha256 && response.found {
        metadata["sha256"] = body_sha256(&staged.directory.path().join("body"))?.into();
    }
    let metadata = metadata.to_string();
    if metadata.len() > transfer::MAX_HEADER_BYTES + 256 {
        return Err(failed("response metadata exceeds 64 KiB"));
    }
    std::fs::write(staged.directory.path().join("response.json"), metadata)
        .map_err(|_| failed("writing response metadata failed"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for path in [
            staged.directory.path().join("body"),
            staged.directory.path().join("response.json"),
        ] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
                .map_err(|_| failed("setting response permissions failed"))?;
        }
        std::fs::set_permissions(
            staged.directory.path(),
            std::fs::Permissions::from_mode(0o755),
        )
        .map_err(|_| failed("setting response permissions failed"))?;
    }
    if tokio::time::Instant::now() >= deadline {
        return Err(Error::Timeout(limits.artifact_download_timeout));
    }
    staged.close_body();
    crate::directory_blob::publish_atomic_directory(label, staged.directory.path(), absolute)
}

fn failed(reason: impl Into<String>) -> Error {
    Error::FetchResponse {
        reason: reason.into(),
    }
}

fn body_sha256(path: &Path) -> Result<String> {
    let unreadable = |_| failed("hashing response body failed");
    let mut body = std::fs::File::open(path).map_err(unreadable)?;
    let mut hasher = IntegrityHasher::new(crate::IntegrityAlgorithm::Sha256);
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut body, &mut buffer).map_err(unreadable)?;
        if read == 0 {
            return Ok(hasher.finish());
        }
        hasher.update(&buffer[..read]);
    }
}

fn check_size(size: u64, bound: u64) -> Result<()> {
    if size > bound {
        return Err(Error::ExecutorResourceLimit {
            executor: crate::Executor::Local.name().to_string(),
            resource: "response bytes",
            limit: bound,
        });
    }
    Ok(())
}

fn verify(
    source: &str,
    hasher: Option<IntegrityHasher>,
    integrity: Option<&Integrity>,
) -> Result<()> {
    if let (Some(hasher), Some(pin)) = (hasher, integrity) {
        let actual = hasher.finish();
        if actual != pin.hex {
            return Err(failed(format!(
                "{source} does not match its expected checksum: its {} is {actual} instead of {}",
                pin.algorithm.name(),
                pin.hex
            )));
        }
    }
    Ok(())
}

async fn append(
    staged: Arc<StagedResponse>,
    bytes: bytes::Bytes,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    file_step(lease, "fetch_response", "body", move || {
        staged.with_body(|mut body| body.write_all(&bytes))
    })
    .await
}
