use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use struo_cas::Digest;
use struo_frontend::GraphTarget;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = struo_frontend::deferred_graph::MAX_CONTINUATION_BYTES as u64;
const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;
pub(in crate::analysis) const MEMORY_BYTES: u64 = 8 * (MAX_TOTAL_BYTES + MAX_PATH_BYTES as u64);

struct ScannedRoot {
    kind: &'static str,
    entries: Vec<String>,
    admitted_entries: usize,
    admitted_path_bytes: usize,
}

#[derive(Default)]
pub(super) struct RootScanCache {
    entries: Mutex<HashMap<(String, Digest, bool), Arc<ScannedRoot>>>,
}

#[cfg(test)]
pub(super) fn gather(
    workspace: &Path,
    target: &GraphTarget,
    outputs: &BTreeMap<String, Vec<String>>,
) -> Result<serde_json::Value> {
    gather_with_cache(workspace, target, outputs, &BTreeMap::new(), None)
}

#[allow(clippy::too_many_lines)]
pub(super) fn gather_with_cache(
    workspace: &Path,
    target: &GraphTarget,
    outputs: &BTreeMap<String, Vec<String>>,
    digests: &BTreeMap<String, BTreeMap<String, Digest>>,
    cache: Option<&RootScanCache>,
) -> Result<serde_json::Value> {
    let expansion = target.deferred.as_ref().context("missing expansion")?;
    let workspace = std::fs::canonicalize(workspace)?;
    let mut inputs = serde_json::Map::with_capacity(outputs.len());
    let mut total_bytes = expansion.request.argument_bytes()? as u64;
    let mut total_entries = 0;
    let mut path_bytes = 0;
    let filters = expansion
        .request
        .read_if_contains
        .iter()
        .map(|(pattern, needles)| glob::Pattern::new(pattern).map(|glob| (glob, needles)))
        .collect::<Result<Vec<_>, _>>()?;
    for (producer, roots) in outputs {
        let patterns = expansion
            .request
            .read
            .get(producer)
            .into_iter()
            .flatten()
            .map(|pattern| glob::Pattern::new(pattern))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let producer_digests = digests.get(producer);
        let mut trees = Vec::with_capacity(roots.len());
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
            let cache_key = cache
                .and_then(|_| producer_digests.and_then(|map| map.get(root).copied()))
                .map(|digest| {
                    (
                        root.clone(),
                        digest,
                        expansion.request.follow_directory_links,
                    )
                });
            let scanned = if let Some(key) = &cache_key {
                cache.and_then(|store| {
                    store
                        .entries
                        .lock()
                        .expect("scan cache lock")
                        .get(key)
                        .cloned()
                })
            } else {
                None
            };
            let scanned = if let Some(scanned) = scanned {
                admit_counts(
                    scanned.admitted_entries,
                    scanned.admitted_path_bytes,
                    &mut total_entries,
                    &mut path_bytes,
                )?;
                scanned
            } else {
                let scanned = scan_root_uncached(
                    &workspace,
                    &root_path,
                    expansion.request.follow_directory_links,
                    &mut total_entries,
                    &mut path_bytes,
                )?;
                if let (Some(store), Some(key)) = (cache, cache_key) {
                    store
                        .entries
                        .lock()
                        .expect("scan cache lock")
                        .insert(key, Arc::clone(&scanned));
                }
                scanned
            };
            let mut files = serde_json::Map::new();
            if !patterns.is_empty() {
                for relative in &scanned.entries {
                    let selected = Path::new(relative);
                    if !patterns
                        .iter()
                        .any(|pattern| pattern.matches_path(selected))
                    {
                        continue;
                    }
                    let file_path = if scanned.kind == "tree" {
                        root_path.join(selected)
                    } else {
                        root_path.clone()
                    };
                    let text = read_metadata_file(&file_path, &mut total_bytes, |text| {
                        filters.iter().all(|(pattern, needles)| {
                            !pattern.matches_path(selected)
                                || needles.iter().any(|s| text.contains(s))
                        })
                    })?;
                    files.insert(relative.clone(), serde_json::Value::String(text));
                }
            }
            let mut tree = serde_json::Map::with_capacity(4);
            tree.insert(
                "output".to_string(),
                serde_json::Value::String(root.clone()),
            );
            tree.insert(
                "kind".to_string(),
                serde_json::Value::String(scanned.kind.to_string()),
            );
            tree.insert("files".to_string(), serde_json::Value::Object(files));
            tree.insert(
                "entries".to_string(),
                serde_json::Value::Array(
                    scanned
                        .entries
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
            trees.push(serde_json::Value::Object(tree));
        }
        inputs.insert(producer.clone(), serde_json::Value::Array(trees));
    }
    let mut outputs_map = serde_json::Map::with_capacity(outputs.len());
    for (producer, roots) in outputs {
        outputs_map.insert(
            producer.clone(),
            serde_json::Value::Array(
                roots
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            ),
        );
    }
    let mut result = serde_json::Map::with_capacity(2);
    result.insert(
        "outputs".to_string(),
        serde_json::Value::Object(outputs_map),
    );
    result.insert("inputs".to_string(), serde_json::Value::Object(inputs));
    Ok(serde_json::Value::Object(result))
}

fn scan_root_uncached(
    workspace: &Path,
    root_path: &Path,
    follow_directory_links: bool,
    total_entries: &mut usize,
    path_bytes: &mut usize,
) -> Result<Arc<ScannedRoot>> {
    anyhow::ensure!(
        !std::fs::symlink_metadata(root_path)?
            .file_type()
            .is_symlink(),
        "deferred graph output root must not be a symlink"
    );
    let canonical_root = std::fs::canonicalize(root_path)?;
    anyhow::ensure!(
        canonical_root.starts_with(workspace),
        "deferred graph output escapes workspace through a symlink"
    );
    let kind = if std::fs::metadata(root_path)?.is_dir() {
        "tree"
    } else {
        "file"
    };
    let start_entries = *total_entries;
    let start_path_bytes = *path_bytes;
    admit_path(root_path, total_entries, path_bytes)?;
    let mut pending = vec![root_path.to_path_buf()];
    let mut entries = Vec::new();
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path)?;
        let mut directory = metadata.is_dir();
        if metadata.file_type().is_symlink() {
            validate_contained_link(&canonical_root, path.strip_prefix(root_path)?)?;
            if follow_directory_links && path.is_dir() {
                let target = std::fs::canonicalize(&path)?;
                anyhow::ensure!(
                    target.starts_with(&canonical_root),
                    "deferred graph input symlink escapes producer output"
                );
                for ancestor in path
                    .ancestors()
                    .skip(1)
                    .take_while(|p| p.starts_with(root_path))
                {
                    anyhow::ensure!(
                        std::fs::canonicalize(ancestor)? != target,
                        "deferred graph input directory symlink cycle"
                    );
                }
                directory = true;
            }
        }
        if directory {
            for entry in std::fs::read_dir(&path)? {
                let path = entry?.path();
                admit_path(&path, total_entries, path_bytes)?;
                pending.push(path);
            }
            continue;
        }
        let selected = path.strip_prefix(root_path)?;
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
        entries.push(relative);
    }
    entries.sort();
    entries.dedup();
    Ok(Arc::new(ScannedRoot {
        kind,
        entries,
        admitted_entries: *total_entries - start_entries,
        admitted_path_bytes: *path_bytes - start_path_bytes,
    }))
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

fn read_metadata_file(
    path: &Path,
    total_bytes: &mut u64,
    retain: impl FnOnce(&str) -> bool,
) -> Result<String> {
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
    let mut text = String::with_capacity(usize::try_from(length + 1)?);
    std::fs::File::open(path)?
        .take(length + 1)
        .read_to_string(&mut text)?;
    anyhow::ensure!(
        text.len() as u64 == length,
        "deferred graph input changed while reading"
    );
    if !retain(&text) {
        return Ok(String::new());
    }
    *total_bytes = total_bytes.saturating_add(length);
    anyhow::ensure!(
        *total_bytes <= MAX_TOTAL_BYTES,
        "deferred graph inputs and continuation arguments exceed 64 MiB"
    );
    Ok(text)
}

fn admit_counts(
    add_entries: usize,
    add_bytes: usize,
    entries: &mut usize,
    bytes: &mut usize,
) -> Result<()> {
    *entries = entries.saturating_add(add_entries);
    *bytes = bytes.saturating_add(add_bytes);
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

fn admit_path(path: &Path, entries: &mut usize, bytes: &mut usize) -> Result<()> {
    admit_counts(1, path.as_os_str().as_encoded_bytes().len(), entries, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn directory_aliases_stay_inside_the_output_and_cannot_revisit_ancestors() {
        use std::os::unix::fs::symlink;
        let workspace = tempfile::tempdir().unwrap();
        let base = workspace.path().canonicalize().unwrap();
        let root = base.join("source");
        std::fs::create_dir_all(root.join("module/links")).unwrap();
        std::fs::create_dir(root.join("shared")).unwrap();
        std::fs::write(root.join("shared/value"), "data").unwrap();
        symlink("../../shared", root.join("module/links/support")).unwrap();
        let scan = |follow| scan_root_uncached(&base, &root, follow, &mut 0, &mut 0);
        assert_eq!(
            scan(false).unwrap().entries,
            ["module/links/support", "shared/value"]
        );
        assert_eq!(
            scan(true).unwrap().entries,
            ["module/links/support/value", "shared/value"]
        );
        let link = root.join("shared/link");
        symlink("../module", &link).unwrap();
        assert!(scan(true).err().unwrap().to_string().contains("cycle"));
        std::fs::remove_file(&link).unwrap();
        symlink("../..", &link).unwrap();
        assert!(scan(true).err().unwrap().to_string().contains("escapes"));
    }

    #[test]
    fn retained_arguments_and_new_metadata_share_the_exact_input_boundary() {
        let workspace = tempfile::tempdir().unwrap();
        let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": "product", "id": "product"},
            "kind": "product", "verbs": []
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
        expansion.request.args =
            struo_frontend::deferred_graph::DeferredArgs::from(serde_json::Value::String(
                "x".repeat(struo_frontend::deferred_graph::MAX_CONTINUATION_BYTES - 512 - 8),
            ));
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
        Arc::make_mut(target.deferred.as_mut().unwrap())
            .request
            .read_if_contains = BTreeMap::from([("rec*".into(), vec!["abc".into(), "xyz".into()])]);
        let inputs = gather(workspace.path(), &target, &outputs).unwrap();
        assert_eq!(inputs["inputs"]["metadata"][0]["files"]["record"], "");
        std::fs::write(workspace.path().join("record"), "12345xyz").unwrap();
        let inputs = gather(workspace.path(), &target, &outputs).unwrap();
        assert_eq!(
            inputs["inputs"]["metadata"][0]["files"]["record"],
            "12345xyz"
        );
        std::fs::write(workspace.path().join("record"), "123456abc").unwrap();
        assert!(gather(workspace.path(), &target, &outputs).is_err());
    }

    #[test]
    fn root_scan_cache_reuses_matching_digests_and_invalidates_on_digest_change() {
        let workspace = tempfile::TempDir::new().unwrap();
        let dir = workspace.path().join("out/crate");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "alpha").unwrap();

        let mut target: struo_frontend::GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": "product", "id": "product"},
            "kind": "product", "verbs": []
        }))
        .unwrap();
        let expansion: struo_frontend::deferred_graph::DeferredExpansion =
            serde_json::from_value(serde_json::json!({
                "owner": {"package": "", "name": "owner", "id": "owner"},
                "request": {"key": "discover", "after": ["src"],
                    "implementation": "discover", "promises": {"product": "product"},
                    "read": {"src": ["**/*.txt"]}}
            }))
            .unwrap();
        target.deferred = Some(std::sync::Arc::new(expansion));

        let outputs = BTreeMap::from([("src".to_string(), vec!["out/crate".to_string()])]);
        let cache = RootScanCache::default();
        let digest_v1 = BTreeMap::from([(
            "src".to_string(),
            BTreeMap::from([("out/crate".to_string(), struo_cas::Digest::of_bytes(b"v1"))]),
        )]);
        let first = gather_with_cache(
            workspace.path(),
            &target,
            &outputs,
            &digest_v1,
            Some(&cache),
        )
        .unwrap();
        assert_eq!(
            first["inputs"]["src"][0]["files"],
            serde_json::json!({"a.txt": "alpha"})
        );

        // Changing the directory contents with a new digest must miss the cache and see the new file.
        std::fs::write(dir.join("b.txt"), "beta").unwrap();
        let digest_v2 = BTreeMap::from([(
            "src".to_string(),
            BTreeMap::from([("out/crate".to_string(), struo_cas::Digest::of_bytes(b"v2"))]),
        )]);
        let second = gather_with_cache(
            workspace.path(),
            &target,
            &outputs,
            &digest_v2,
            Some(&cache),
        )
        .unwrap();
        assert_eq!(
            second["inputs"]["src"][0]["files"],
            serde_json::json!({"a.txt": "alpha", "b.txt": "beta"})
        );
    }
}
