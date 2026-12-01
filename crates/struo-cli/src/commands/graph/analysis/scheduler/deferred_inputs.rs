use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::path::{Component, Path};

use anyhow::{Context, Result};
use struo_frontend::GraphTarget;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = struo_frontend::deferred_graph::MAX_CONTINUATION_BYTES as u64;
const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MEMORY_BYTES: u64 = 8 * (MAX_TOTAL_BYTES + MAX_PATH_BYTES as u64);

pub(super) fn gather(
    workspace: &Path,
    target: &GraphTarget,
    outputs: &BTreeMap<String, Vec<String>>,
) -> Result<serde_json::Value> {
    let expansion = target.deferred.as_ref().context("missing expansion")?;
    let workspace = std::fs::canonicalize(workspace)?;
    let mut inputs = BTreeMap::new();
    let mut total_bytes = expansion.request.argument_bytes()? as u64;
    let mut total_entries = 0;
    let mut path_bytes = 0;
    for (producer, roots) in outputs {
        let patterns = expansion
            .request
            .read
            .get(producer)
            .into_iter()
            .flatten()
            .map(|pattern| glob::Pattern::new(pattern))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut trees = Vec::new();
        let mut roots = roots.iter().collect::<Vec<_>>();
        roots.sort();
        roots.dedup();
        for root in roots {
            anyhow::ensure!(
                !root.is_empty()
                    && Path::new(root)
                        .components()
                        .all(|part| matches!(part, Component::Normal(_))),
                "deferred graph output must be workspace-relative without parent components"
            );
            let root_path = workspace.join(root);
            anyhow::ensure!(
                !std::fs::symlink_metadata(&root_path)?
                    .file_type()
                    .is_symlink(),
                "deferred graph output root must not be a symlink"
            );
            let canonical_root = std::fs::canonicalize(&root_path)?;
            anyhow::ensure!(
                canonical_root.starts_with(&workspace),
                "deferred graph output escapes workspace through a symlink"
            );
            let kind = if std::fs::metadata(&root_path)?.is_dir() {
                "tree"
            } else {
                "file"
            };
            admit_path(&root_path, &mut total_entries, &mut path_bytes)?;
            let mut pending = vec![root_path.clone()];
            let mut files = BTreeMap::new();
            let mut entries = Vec::new();
            while let Some(path) = pending.pop() {
                let metadata = std::fs::symlink_metadata(&path)?;
                if metadata.file_type().is_symlink() {
                    validate_contained_link(&canonical_root, path.strip_prefix(&root_path)?)?;
                }
                if metadata.is_dir() {
                    for entry in std::fs::read_dir(&path)? {
                        let path = entry?.path();
                        admit_path(&path, &mut total_entries, &mut path_bytes)?;
                        pending.push(path);
                    }
                    continue;
                }
                let selected = path.strip_prefix(&root_path)?;
                let selected = if selected.as_os_str().is_empty() {
                    path.file_name()
                        .map(Path::new)
                        .context("output has no filename")?
                } else {
                    selected
                };
                let relative = selected
                    .to_str()
                    .context("deferred graph path is not UTF-8")?
                    .replace('\\', "/");
                entries.push(relative.clone());
                if !patterns
                    .iter()
                    .any(|pattern| pattern.matches_path(selected))
                {
                    continue;
                }
                let text = read_metadata_file(&path, &mut total_bytes)?;
                files.insert(relative, text);
            }
            entries.sort();
            entries.dedup();
            trees.push(serde_json::json!({"output": root, "kind": kind, "files": files, "entries": entries}));
        }
        inputs.insert(producer, trees);
    }
    Ok(serde_json::json!({"outputs": outputs, "inputs": inputs}))
}

fn validate_contained_link(root: &Path, relative: &Path) -> Result<()> {
    let mut pending = relative
        .components()
        .map(|part| part.as_os_str().to_owned())
        .collect::<VecDeque<_>>();
    let mut resolved = root.to_path_buf();
    let mut links = 0;
    let mut link_bytes = 0;
    while let Some(part) = pending.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::Normal(name)) => resolved.push(name),
            Some(Component::CurDir) => continue,
            Some(Component::ParentDir) => {
                anyhow::ensure!(
                    resolved != root,
                    "deferred graph input symlink escapes producer output"
                );
                resolved.pop();
                continue;
            }
            _ => anyhow::bail!("deferred graph input symlink escapes producer output"),
        }
        let metadata = match std::fs::symlink_metadata(&resolved) {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue
            }
            Err(error) => return Err(error.into()),
        };
        if !metadata.file_type().is_symlink() {
            continue;
        }
        links += 1;
        anyhow::ensure!(links <= 40, "deferred graph input symlink exceeds 40 hops");
        let target = std::fs::read_link(&resolved)?;
        link_bytes += target.as_os_str().as_encoded_bytes().len();
        anyhow::ensure!(
            link_bytes <= MAX_PATH_BYTES,
            "deferred graph input symlink paths exceed 16 MiB"
        );
        resolved.pop();
        let target = if target.is_absolute() {
            resolved = root.to_path_buf();
            contained_absolute_suffix(root, &target)?
        } else {
            target.as_path()
        };
        for part in target.components().rev() {
            pending.push_front(part.as_os_str().to_owned());
        }
    }
    Ok(())
}

fn contained_absolute_suffix<'a>(root: &Path, target: &'a Path) -> Result<&'a Path> {
    let mut prefix = std::path::PathBuf::new();
    for part in target.components() {
        prefix.push(part.as_os_str());
        if std::fs::canonicalize(&prefix).is_ok_and(|canonical| canonical == root) {
            return Ok(target.strip_prefix(prefix)?);
        }
    }
    anyhow::bail!("deferred graph input symlink escapes producer output")
}

fn read_metadata_file(path: &Path, total_bytes: &mut u64) -> Result<String> {
    let metadata = std::fs::metadata(path)?;
    anyhow::ensure!(
        metadata.is_file(),
        "deferred graph metadata input is not a regular file"
    );
    let length = metadata.len();
    anyhow::ensure!(
        length <= MAX_FILE_BYTES,
        "deferred graph input exceeds 16 MiB"
    );
    *total_bytes = total_bytes.saturating_add(length);
    anyhow::ensure!(
        *total_bytes <= MAX_TOTAL_BYTES,
        "deferred graph inputs and continuation arguments exceed 64 MiB"
    );
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(length + 1)
        .read_to_string(&mut text)?;
    anyhow::ensure!(
        text.len() as u64 == length,
        "deferred graph input changed while reading"
    );
    Ok(text)
}

fn admit_path(path: &Path, entries: &mut usize, bytes: &mut usize) -> Result<()> {
    *entries += 1;
    *bytes = bytes.saturating_add(path.as_os_str().as_encoded_bytes().len());
    anyhow::ensure!(
        *entries <= 100_000,
        "deferred graph input exceeds 100000 entries"
    );
    anyhow::ensure!(
        *bytes <= MAX_PATH_BYTES,
        "deferred graph input path metadata exceeds 16 MiB"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_arguments_and_new_metadata_share_the_exact_input_boundary() {
        let workspace = tempfile::tempdir().unwrap();
        let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": "product", "id": "product"},
            "kind": "product", "capabilities": []
        }))
        .unwrap();
        let mut expansion: struo_frontend::deferred_graph::DeferredExpansion =
            serde_json::from_value(serde_json::json!({
                "owner": {"package": "", "name": "owner", "id": "owner"},
                "request": {"key": "discover", "after": ["metadata"],
                    "implementation": "discover", "promises": {"product": "product"},
                    "read": {"metadata": ["record"]}}
            }))
            .unwrap();
        expansion.request.args = serde_json::Value::String(
            "x".repeat(struo_frontend::deferred_graph::MAX_CONTINUATION_BYTES - 512 - 8),
        );
        assert_eq!(
            expansion.request.argument_bytes().unwrap() as u64,
            MAX_TOTAL_BYTES - 8
        );
        target.deferred = Some(std::sync::Arc::new(expansion));
        let outputs = BTreeMap::from([("metadata".into(), vec!["record".into()])]);
        std::fs::write(workspace.path().join("record"), "12345678").unwrap();
        let inputs = gather(workspace.path(), &target, &outputs).unwrap();
        assert_eq!(
            inputs["inputs"]["metadata"][0]["files"]["record"],
            "12345678"
        );
        std::fs::write(workspace.path().join("record"), "123456789").unwrap();
        let error = gather(workspace.path(), &target, &outputs).unwrap_err();
        assert!(error
            .to_string()
            .contains("inputs and continuation arguments exceed 64 MiB"));
    }
}
