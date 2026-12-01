use std::io::Read as _;
use std::path::Path;

use crate::{Error, ExecutionPermit, ExtractFormat, RemoteIoLimits, Result, WorkspacePath};

use super::{canonicalize_existing_prefix, download, fs::remove_path_blocking, spawn_admitted};

impl crate::Action {
    /// Validate filesystem relationships before execution or cache restoration.
    /// Missing generated inputs are allowed here and checked at execution.
    pub fn validate_workspace_paths(&self, workspace_root: &Path) -> Result<()> {
        if let Self::CopyPath {
            destination,
            mode: crate::CopyPathMode::Tree,
            ..
        } = self
        {
            super::validate_tree_copy_destination(destination, workspace_root)?;
        }
        if let Self::FetchResponse {
            url, destination, ..
        } = self
        {
            super::fetch_response::validate_request(self)?;
            super::fetch_response::validate_workspace(url, destination, workspace_root)?;
        }
        if let Self::GitAcquire {
            url,
            revision,
            destination,
            submodules,
            ..
        } = self
        {
            super::git::validate_workspace(url, revision, destination, submodules, workspace_root)?;
        }
        if let Self::ExtractArchive {
            source,
            destination,
            ..
        } = self
        {
            validate_paths(
                &source.resolve(workspace_root),
                &destination.resolve(workspace_root),
            )
            .map_err(|error| file_error(&destination.resolve(workspace_root), error))?;
        }
        Ok(())
    }
}

fn validate_paths(source: &Path, destination: &Path) -> std::io::Result<()> {
    let input = canonicalize_existing_prefix(source);
    let output = canonicalize_existing_prefix(destination);
    if source.starts_with(destination)
        || destination.starts_with(source)
        || input.starts_with(&output)
        || output.starts_with(&input)
        || std::fs::symlink_metadata(source).is_ok_and(|m| m.file_type().is_symlink())
        || std::fs::symlink_metadata(destination).is_ok_and(|m| m.file_type().is_symlink())
        || (output.exists() && input.exists() && same_file::is_same_file(&input, &output)?)
    {
        return Err(std::io::Error::other(
            "extract_archive paths overlap or name a symbolic link",
        ));
    }
    Ok(())
}

pub(super) async fn extract_archive(
    source: &WorkspacePath,
    destination: &WorkspacePath,
    format: ExtractFormat,
    strip_components: u32,
    workspace_root: &Path,
    lease: Option<&ExecutionPermit>,
) -> Result<()> {
    let source = source.resolve(workspace_root);
    let destination = destination.resolve(workspace_root);
    let limits = lease.map_or_else(RemoteIoLimits::default, ExecutionPermit::io_limits);
    let input = source.clone();
    let length = spawn_admitted(lease, move || {
        let metadata = std::fs::symlink_metadata(input)?;
        if !metadata.is_file() || metadata.len() > limits.max_archive_bytes {
            return Err(std::io::Error::other(
                "archive must be a regular file within the archive byte limit",
            ));
        }
        Ok(metadata.len())
    })
    .await
    .map_err(|error| file_error(&source, std::io::Error::other(error)))?
    .map_err(|error| file_error(&source, error))?;
    let expansion = download::expansion_bound(Some(length), limits);
    let staging = match lease {
        Some(lease) => Some(
            lease
                .acquire_staging(length.saturating_add(expansion))
                .await?,
        ),
        None => None,
    };
    let error_path = destination.clone();
    spawn_admitted(lease, move || {
        let _staging = staging;
        validate_paths(&source, &destination)?;
        let input = source.canonicalize()?;
        let parent = destination
            .parent()
            .ok_or_else(|| std::io::Error::other("archive destination needs a parent"))?;
        std::fs::create_dir_all(parent)?;
        let scratch = tempfile::Builder::new()
            .prefix(".struo-extract-")
            .tempdir_in(parent)?;
        let archive = scratch.path().join("archive");
        let mut snapshot = std::fs::File::create(&archive)?;
        let copied = std::io::copy(
            &mut std::fs::File::open(input)?.take(length.saturating_add(1)),
            &mut snapshot,
        )?;
        if copied != length {
            return Err(std::io::Error::other(
                "archive changed size while being staged",
            ));
        }
        drop(snapshot);
        let staged_output = scratch.path().join("output");
        let result = match format {
            ExtractFormat::Zip => download::extract_zip_archive(
                &archive,
                &staged_output,
                strip_components,
                limits,
                expansion,
            ),
            format => download::extract_tar_archive(
                &archive,
                format,
                &staged_output,
                strip_components,
                limits,
                expansion,
            ),
        };
        result.map_err(|error| std::io::Error::other(error.to_string()))?;
        remove_path_blocking(&destination)?;
        std::fs::rename(staged_output, destination)
    })
    .await
    .map_err(|error| file_error(&error_path, std::io::Error::other(error)))?
    .map_err(|error| file_error(&error_path, error))
}

fn file_error(path: &Path, source: std::io::Error) -> Error {
    Error::FileAction {
        action: "extract_archive",
        path: path.display().to_string(),
        source,
    }
}
