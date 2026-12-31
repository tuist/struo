use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use unicase::UniCase;
use unicode_normalization::UnicodeNormalization;

use crate::{RemoteIoLimits, Result};

use super::{
    invalid,
    process::{BatchItem, Git},
};

struct Entry<'a> {
    mode: &'a str,
    oid: &'a str,
    size: u64,
    path: &'a str,
}

#[derive(Default)]
pub(super) struct Budget {
    bytes: u64,
    entries: usize,
    metadata: u64,
}

impl Budget {
    pub(super) fn charge_metadata(&mut self, bytes: u64, limits: RemoteIoLimits) -> Result<()> {
        self.metadata = self.metadata.saturating_add(bytes);
        if self.metadata > limits.max_metadata_bytes / 2 {
            return Err(invalid("recursive source metadata limit exceeded"));
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn materialize(
    git: &Git,
    repository: &Path,
    revision: &str,
    output: &Path,
    limits: RemoteIoLimits,
    policy: &str,
    omit_absolute_links: bool,
    budget: &mut Budget,
) -> Result<Vec<(String, String)>> {
    let metadata = git
        .capture(
            repository,
            &["ls-tree", "-r", "-t", "-l", "-z", "--full-tree", revision],
            limits.max_metadata_bytes / 4,
        )
        .await?;
    let entries = parse_entries(&metadata, revision.len(), limits, policy, budget)?;
    let mut links = Vec::new();
    let mut normalized_dirs = HashSet::<PathBuf>::new();
    tokio::fs::create_dir(output)
        .await
        .map_err(|_| invalid("cannot create source tree"))?;
    normalize_directory(output).await?;
    normalized_dirs.insert(output.to_path_buf());
    let mut batch_items = Vec::new();
    let mut batch_paths = Vec::new();
    let mut symlink_paths = HashSet::<String>::new();
    for entry in &entries {
        if entry.mode == "120000" {
            symlink_paths.insert(path_key(entry.path));
        }
    }
    for entry in entries {
        if entry.mode == "160000" {
            links.push((entry.path.to_owned(), entry.oid.to_owned()));
            continue;
        }
        let path = output.join(entry.path);
        if entry.mode == "120000" {
            batch_items.push(BatchItem {
                oid: entry.oid,
                output: None,
                size: entry.size,
                executable: false,
            });
            batch_paths.push((entry.path, path));
        } else {
            create_parent(&path, output, &mut normalized_dirs).await?;
            batch_items.push(BatchItem {
                oid: entry.oid,
                output: Some(path.clone()),
                size: entry.size,
                executable: entry.mode == "100755",
            });
            batch_paths.push((entry.path, path));
        }
    }
    let symlinks = git.cat_file_batch(repository, &batch_items).await?;
    for (index, target) in symlinks {
        let (logical_path, path) = &batch_paths[index];
        if omit_absolute_links && target.starts_with(b"/") {
            tracing::debug!(path = logical_path, "left out an absolute symbolic link");
            continue;
        }
        create_parent(path, output, &mut normalized_dirs).await?;
        create_link(&target, logical_path, path, &symlink_paths).await?;
    }
    Ok(links)
}

async fn create_parent(
    path: &Path,
    output: &Path,
    normalized: &mut HashSet<PathBuf>,
) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("invalid source parent"))?;
    if normalized.contains(parent) {
        return Ok(());
    }
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|_| invalid("cannot create source directory"))?;
    for directory in parent
        .ancestors()
        .take_while(|directory| directory.starts_with(output))
    {
        if normalized.insert(directory.to_path_buf()) {
            normalize_directory(directory).await?;
        }
    }
    Ok(())
}

pub(super) async fn normalize_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .await
            .map_err(|_| invalid("cannot normalize source directory mode"))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn parse_entries<'a>(
    metadata: &'a [u8],
    oid_length: usize,
    limits: RemoteIoLimits,
    policy: &str,
    budget: &mut Budget,
) -> Result<Vec<Entry<'a>>> {
    let mut entries = Vec::new();
    let mut trees = Vec::new();
    let mut names = BTreeMap::<String, (String, bool)>::new();
    let mut total = budget.bytes;
    let mut metadata_used = budget.metadata;
    let mut entry_count = budget.entries;
    if !metadata.is_empty() && metadata.last() != Some(&0) {
        return Err(invalid("unterminated Git tree metadata"));
    }
    for record in metadata
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        if entry_count >= limits.max_archive_entries {
            return Err(invalid("source tree entry limit exceeded"));
        }
        entry_count = entry_count.saturating_add(1);
        let record = std::str::from_utf8(record)
            .map_err(|_| invalid("non-UTF-8 source paths are unsupported"))?;
        let (header, path) = record
            .split_once('\t')
            .ok_or_else(|| invalid("invalid Git tree record"))?;
        let fields: Vec<_> = header.split_ascii_whitespace().take(5).collect();
        let gitlink = fields.first() == Some(&"160000");
        if gitlink && policy == "reject" {
            return Err(invalid(
                "source tree contains a submodule; submodules = 'reject' forbids gitlinks",
            ));
        }
        let tree = fields.first() == Some(&"040000");
        if fields.len() != 4
            || if tree {
                fields[1] != "tree" || fields[3] != "-"
            } else if gitlink {
                fields[1] != "commit" || fields[3] != "-"
            } else {
                fields[1] != "blob" || !matches!(fields[0], "100644" | "100755" | "120000")
            }
        {
            return Err(invalid("unsupported Git tree entry"));
        }
        let oid = fields[2];
        if oid.len() != oid_length || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid("invalid Git tree entry object ID"));
        }
        let size: u64 = if tree || gitlink {
            0
        } else {
            fields[3]
                .parse()
                .map_err(|_| invalid("invalid Git blob length"))?
        };
        total = total
            .checked_add(size)
            .ok_or_else(|| invalid("source tree size overflow"))?;
        if total > limits.max_archive_bytes {
            return Err(invalid("source tree byte limit exceeded"));
        }
        register_path(path, tree, &mut names, &mut metadata_used, limits)?;
        metadata_used = metadata_used.saturating_add(64);
        if metadata_used > limits.max_metadata_bytes / 2 {
            return Err(invalid("source entry metadata limit exceeded"));
        }
        if tree {
            trees.push(path);
        } else if !gitlink || policy == "recursive" {
            entries.push(Entry {
                mode: fields[0],
                oid,
                size,
                path,
            });
        }
    }
    for tree in trees {
        let prefix = format!("{}/", path_key(tree));
        if !names
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(name, _)| name.starts_with(&prefix))
        {
            return Err(invalid("source tree contains an unsupported empty subtree"));
        }
    }
    budget.bytes = total;
    budget.metadata = metadata_used;
    budget.entries = entry_count;
    Ok(entries)
}

fn path_key(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    // Unicode canonical caseless matching, only for comparison. Keep Git's spelling on disk.
    UniCase::new(path.nfd().collect::<String>())
        .to_folded_case()
        .nfd()
        .collect()
}

fn register_path(
    path: &str,
    tree: bool,
    names: &mut BTreeMap<String, (String, bool)>,
    metadata_used: &mut u64,
    limits: RemoteIoLimits,
) -> Result<()> {
    validate_path(path)?;
    let mut prefix = String::new();
    let mut components = path.split('/').peekable();
    while let Some(component) = components.next() {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(component);
        let directory = tree || components.peek().is_some();
        let folded = path_key(&prefix);
        if let Some((existing, was_directory)) = names.get(&folded) {
            if existing != &prefix || !directory || !was_directory {
                return Err(invalid(
                    "source paths collide or traverse a non-directory entry",
                ));
            }
        } else {
            if names.len() >= limits.max_archive_entries {
                return Err(invalid("source directory entry limit exceeded"));
            }
            *metadata_used =
                metadata_used.saturating_add((prefix.len() + folded.len()) as u64 + 128);
            if *metadata_used > limits.max_metadata_bytes / 2 {
                return Err(invalid("source path metadata limit exceeded"));
            }
            names.insert(folded, (prefix.clone(), directory));
        }
    }
    Ok(())
}

pub(super) fn validate_path(path: &str) -> Result<()> {
    if path.is_empty() || path.len() > 4096 {
        return Err(invalid("invalid source path length"));
    }
    for component in path.split('/') {
        let lower = path_key(component);
        let stem = lower.split('.').next().unwrap_or_default();
        let device_number = stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"));
        // HFS+ ignores these characters when comparing names, including .git.
        let unsafe_char = component.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
        });
        if component.is_empty()
            || component.len() > 255
            || component == "."
            || component == ".."
            || lower == ".git"
            || lower.starts_with("git~")
            || component.ends_with(['.', ' '])
            || component.contains(['\\', ':', '<', '>', '"', '|', '*'])
            || unsafe_char
            || matches!(stem, "con" | "prn" | "aux" | "nul")
            || device_number.is_some_and(|n| {
                matches!(n.as_bytes(), [b'1'..=b'9']) || matches!(n, "¹" | "²" | "³")
            })
        {
            return Err(invalid("unsafe or nonportable source path"));
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    if path.contains('?') {
        return Err(invalid(&format!(
            "Git path `{path}` contains `?`, which Struo supports only on Linux and macOS"
        )));
    }
    Ok(())
}

fn validate_symlink_target(
    logical_path: &str,
    target: &str,
    symlink_paths: &HashSet<String>,
) -> Result<()> {
    if target.is_empty()
        || target.len() > 4096
        || target.starts_with('/')
        || target.contains('\\')
        || target.chars().any(char::is_control)
    {
        return Err(invalid("symbolic links must stay within the source tree"));
    }
    let mut stack: Vec<String> = logical_path
        .rsplit_once('/')
        .map_or_else(Vec::new, |(parent, _)| {
            parent.split('/').map(str::to_owned).collect()
        });
    for component in target.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            if stack.pop().is_none() {
                return Err(invalid("symbolic links must stay within the source tree"));
            }
            continue;
        }
        validate_path(component)
            .map_err(|_| invalid("symbolic links must use safe relative targets"))?;
        stack.push(component.to_owned());
        let prefix = path_key(&stack.join("/"));
        if symlink_paths.contains(&prefix) {
            return Err(invalid(
                "symbolic links cannot target another symbolic link",
            ));
        }
    }
    if stack.is_empty() {
        return Err(invalid("symbolic links cannot target the source tree root"));
    }
    Ok(())
}

async fn create_link(
    target: &[u8],
    logical_path: &str,
    path: &Path,
    symlink_paths: &HashSet<String>,
) -> Result<()> {
    let target =
        std::str::from_utf8(target).map_err(|_| invalid("non-UTF-8 symbolic link target"))?;
    validate_symlink_target(logical_path, target, symlink_paths)?;
    #[cfg(unix)]
    {
        tokio::fs::symlink(target, path)
            .await
            .map_err(|_| invalid("cannot create source symbolic link"))
    }
    // Creating links can need elevated rights on Windows, so write what Git
    // checks out there by default: a file that holds the link's target.
    #[cfg(not(unix))]
    {
        tokio::fs::write(path, target)
            .await
            .map_err(|_| invalid("cannot write source symbolic link"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(metadata: &[u8], oid_length: usize, limits: RemoteIoLimits) -> Result<Vec<Entry<'_>>> {
        parse_entries(
            metadata,
            oid_length,
            limits,
            "reject",
            &mut Budget::default(),
        )
    }

    #[test]
    fn omit_policy_skips_gitlinks_without_rejecting_them() {
        let oid = "ab".repeat(20);
        let record = format!(
            "100644 blob {oid} 5\tCargo.toml\0040000 tree {oid} -\tvendor\0160000 commit {oid} -\tvendor/sub\0"
        );
        let omitted = parse_entries(
            record.as_bytes(),
            40,
            RemoteIoLimits::default(),
            "omit",
            &mut Budget::default(),
        )
        .unwrap();
        assert_eq!(omitted.len(), 1);
        assert_eq!(omitted[0].path, "Cargo.toml");
    }

    #[test]
    fn unicode_tree_preserves_git_spelling_and_rejects_aliases() {
        let oid = "ab".repeat(20);
        let dir = "πשּׁµ𝄞🇺🇳x̱̄";
        let path = format!("{dir}/Cafe\u{301}.swift");
        let record = format!("040000 tree {oid} -\t{dir}\x00100644 blob {oid} 1\t{path}\0");
        let entries = parse(record.as_bytes(), 40, RemoteIoLimits::default()).unwrap();
        assert_eq!(entries[0].path, path);
        for (first, second) in [
            ("Café", "Cafe\u{301}"),
            ("É/a", "é/b"),
            ("Straße", "STRASSE"),
        ] {
            let records =
                format!("100644 blob {oid} 1\t{first}\x00100644 blob {oid} 1\t{second}\0");
            assert!(parse(records.as_bytes(), 40, RemoteIoLimits::default()).is_err());
        }
    }

    #[test]
    fn unicode_symlinks_cannot_traverse_an_alias() {
        let links = HashSet::from(["cafe\u{301}".to_owned()]);
        assert!(validate_symlink_target("link", "CAFÉ/file", &links).is_err());
        assert!(validate_symlink_target("link", "π/file", &links).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn question_mark_error_names_the_unsupported_git_path() {
        let path = "Pages/What is Dip?.xcplaygroundpage";
        let error = validate_path(path).unwrap_err().to_string();
        assert!(error.contains(path), "{error}");
        assert!(error.contains("Linux and macOS"), "{error}");
    }

    #[test]
    fn hostile_git_tree_records_are_rejected() {
        let oid = "ab".repeat(20);
        for path in [
            "../outside",
            "/absolute",
            ".git/config",
            ".GIT/config",
            "a/../../outside",
            "a\\b",
            "a*b",
            "a?/../outside",
            "NUL.txt",
            "COM¹.txt",
            "a\u{85}b",
            ".g\u{200c}it/config",
            "name.",
            "a:b",
            "git~1/config",
        ] {
            let metadata = format!("100644 blob {oid} 1\t{path}\0");
            assert!(
                parse(metadata.as_bytes(), 40, RemoteIoLimits::default()).is_err(),
                "{path}"
            );
        }
        let metadata =
            format!("100644 blob {oid} 1\tName\0\x31\x30\x30\x36\x34\x34 blob {oid} 1\tname\0");
        assert!(parse(metadata.as_bytes(), 40, RemoteIoLimits::default()).is_err());
        let metadata =
            format!("120000 blob {oid} 1\ta\0\x31\x30\x30\x36\x34\x34 blob {oid} 1\ta/b\0");
        assert!(parse(metadata.as_bytes(), 40, RemoteIoLimits::default()).is_err());
    }

    #[test]
    fn source_bytes_and_entries_are_bounded_before_export() {
        let oid = "ab".repeat(20);
        let metadata = format!("100644 blob {oid} 8\tfile\0");
        let limits = RemoteIoLimits {
            max_archive_bytes: 7,
            ..RemoteIoLimits::default()
        };
        assert!(parse(metadata.as_bytes(), 40, limits).is_err());
        let limits = RemoteIoLimits {
            max_archive_entries: 0,
            ..RemoteIoLimits::default()
        };
        assert!(parse(metadata.as_bytes(), 40, limits).is_err());
    }

    #[test]
    fn tree_enumeration_rejects_empty_subtrees_but_keeps_nonempty_and_empty_roots() {
        let oid = "ab".repeat(20);
        let directory = format!("040000 tree {oid} -\tdir\0");
        let error = parse(directory.as_bytes(), 40, RemoteIoLimits::default())
            .err()
            .unwrap();
        assert!(error.to_string().contains("empty subtree"));
        let nested = format!("{directory}040000 tree {oid} -\tdir/nested\0");
        assert!(parse(nested.as_bytes(), 40, RemoteIoLimits::default()).is_err());
        let nonempty = format!("{nested}100644 blob {oid} 1\tdir/nested/file\0");
        assert_eq!(
            parse(nonempty.as_bytes(), 40, RemoteIoLimits::default())
                .unwrap()
                .len(),
            1
        );
        assert!(parse(b"", 40, RemoteIoLimits::default())
            .unwrap()
            .is_empty());
        let limits = RemoteIoLimits {
            max_archive_entries: 1,
            ..RemoteIoLimits::default()
        };
        assert!(parse(nonempty.as_bytes(), 40, limits).is_err());
    }
}
