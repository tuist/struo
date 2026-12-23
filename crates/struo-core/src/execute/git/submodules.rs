use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{RemoteIoLimits, Result};

use super::{invalid, process::Git, tree, validate_repository_url};

#[allow(clippy::too_many_arguments)]
pub(super) async fn materialize(
    git: &Git,
    scratch: &Path,
    url: &str,
    revision: &str,
    output: &Path,
    publication: &Path,
    policy: &str,
    omit_absolute_links: bool,
    limits: RemoteIoLimits,
) -> Result<Vec<String>> {
    let mut pending = vec![(url.to_owned(), revision.to_owned(), PathBuf::new())];
    let mut sources = Vec::new();
    let mut budget = tree::Budget::default();
    let mut count = 0_usize;
    while let Some((url, revision, relative)) = pending.pop() {
        count += 1;
        if count > limits.max_archive_entries {
            return Err(invalid("recursive source repository limit exceeded"));
        }
        budget.charge_metadata(url.len() as u64 + 64, limits)?;
        sources.push(url.clone());
        // Each parent supplies its children's pins and remote base, so discovery is sequential.
        let repository = scratch.join(format!("repository-{count}"));
        if let Ok(source) = reqwest::Url::parse(&url)
            .map_err(|_| invalid("invalid repository URL"))?
            .to_file_path()
        {
            let source = crate::execute::canonicalize_existing_prefix(&source);
            let physical = reqwest::Url::from_file_path(&source)
                .map_err(|()| invalid("cannot retain canonical local source"))?
                .to_string();
            if physical != url {
                budget.charge_metadata(physical.len() as u64 + 64, limits)?;
                sources.push(physical);
            }
            let publication = crate::execute::canonicalize_existing_prefix(publication);
            if source.starts_with(scratch)
                || scratch.starts_with(&source)
                || source.starts_with(&publication)
                || publication.starts_with(&source)
            {
                return Err(invalid("submodule source and destination must not overlap"));
            }
        }
        fetch(git, &repository, &url, &revision, limits).await?;
        let destination = output.join(&relative);
        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|_| invalid("cannot create submodule parent"))?;
            for directory in parent
                .ancestors()
                .take_while(|directory| directory.starts_with(output))
            {
                tree::normalize_directory(directory).await?;
            }
        }
        let links = tree::materialize(
            git,
            &repository,
            &revision,
            &destination,
            limits,
            policy,
            omit_absolute_links,
            &mut budget,
        )
        .await?;
        if links.is_empty() {
            continue;
        }
        let mappings = mappings(git, &repository, &revision, limits).await?;
        for (path, pin) in links {
            let remote = mappings
                .get(&path)
                .ok_or_else(|| invalid("gitlink is missing a unique .gitmodules mapping"))?;
            let remote = resolve_url(&url, remote)?;
            let relative = relative.join(path);
            let path = relative
                .to_str()
                .ok_or_else(|| invalid("non-UTF-8 submodule path"))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            tree::validate_path(&path)?;
            budget.charge_metadata((path.len() + remote.len() + pin.len() + 128) as u64, limits)?;
            if pending.len().saturating_add(count) >= limits.max_archive_entries {
                return Err(invalid("recursive source repository limit exceeded"));
            }
            pending.push((remote, pin, relative));
        }
    }
    Ok(sources)
}

async fn fetch(
    git: &Git,
    repository: &Path,
    url: &str,
    revision: &str,
    limits: RemoteIoLimits,
) -> Result<()> {
    validate_repository_url(url)?;
    if let Ok(source) = reqwest::Url::parse(url)
        .map_err(|_| invalid("invalid repository URL"))?
        .to_file_path()
    {
        super::local::validate_source(&source)?;
        if source.starts_with(repository) || repository.starts_with(&source) {
            return Err(invalid("repository and source staging overlap"));
        }
    }
    tokio::fs::create_dir(repository)
        .await
        .map_err(|_| invalid("cannot create private repository"))?;
    let format = if revision.len() == 64 {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    git.capture(
        repository,
        &["init", "--bare", "--quiet", "--template=", format],
        limits.control_bytes(),
    )
    .await?;
    git.capture(
        repository,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--depth=1",
            "--",
            url,
            revision,
        ],
        limits.control_bytes(),
    )
    .await?;
    let kind = git
        .capture(
            repository,
            &["cat-file", "-t", revision],
            limits.control_bytes(),
        )
        .await?;
    if kind != b"commit\n" {
        return Err(invalid(
            "pinned object must itself be a commit, not a tag, tree or blob",
        ));
    }
    let actual = git
        .capture(
            repository,
            &["rev-parse", "--verify", revision],
            limits.control_bytes(),
        )
        .await?;
    if actual != format!("{revision}\n").as_bytes() {
        return Err(invalid("commit ID verification failed"));
    }
    git.capture(
        repository,
        &[
            "fsck",
            "--strict",
            "--no-reflogs",
            "--no-dangling",
            revision,
        ],
        limits.control_bytes(),
    )
    .await?;
    Ok(())
}

async fn mappings(
    git: &Git,
    repository: &Path,
    revision: &str,
    limits: RemoteIoLimits,
) -> Result<BTreeMap<String, String>> {
    let blob = format!("{revision}:.gitmodules");
    let bytes = git
        .capture(
            repository,
            &[
                "config",
                "--no-includes",
                "--null",
                "--blob",
                &blob,
                "--list",
            ],
            limits.max_metadata_bytes / 4,
        )
        .await?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid("non-UTF-8 .gitmodules mapping"))?;
    let mut modules = BTreeMap::<&str, (Option<&str>, Option<&str>)>::new();
    for record in text.split_terminator('\0') {
        let (key, value) = match record.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (record, None),
        };
        let Some(key) = key.strip_prefix("submodule.") else {
            continue;
        };
        let Some((name, field)) = key.rsplit_once('.') else {
            continue;
        };
        if !matches!(field, "path" | "url") {
            continue;
        }
        let value = value.ok_or_else(|| invalid("invalid .gitmodules record"))?;
        let module = modules.entry(name).or_default();
        let slot = if field == "path" {
            &mut module.0
        } else {
            &mut module.1
        };
        if slot.replace(value).is_some() {
            return Err(invalid("duplicate .gitmodules path or URL"));
        }
    }
    let mut paths = BTreeMap::new();
    for (_, (path, url)) in modules {
        let (Some(path), Some(url)) = (path, url) else {
            return Err(invalid("incomplete .gitmodules mapping"));
        };
        tree::validate_path(path)?;
        if paths.insert(path.to_owned(), url.to_owned()).is_some() {
            return Err(invalid("duplicate .gitmodules path"));
        }
    }
    Ok(paths)
}

pub(super) fn resolve_url(parent: &str, remote: &str) -> Result<String> {
    let url = if remote.starts_with("./") || remote.starts_with("../") {
        let base = reqwest::Url::parse(&format!("{}/", parent.trim_end_matches('/')))
            .map_err(|_| invalid("invalid parent remote URL"))?;
        base.join(remote)
            .map_err(|_| invalid("invalid relative submodule URL"))?
            .to_string()
    } else {
        remote.to_owned()
    };
    validate_repository_url(&url)?;
    if parent.starts_with("https://") && url.starts_with("file://") {
        return Err(invalid(
            "remote submodules cannot authorize local repository access",
        ));
    }
    Ok(url)
}
