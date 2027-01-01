//! Remember a tree's content digest against a cheap description of the tree.
//!
//! Hashing a directory means reading every byte in it. A build that leaves
//! its inputs alone pays that on every invocation: the snapshot of a locked
//! package taken from a package manager's cache never changes, and neither
//! does an output already sitting on disk from the previous run, yet both get
//! re-read to prove it.
//!
//! Walking the same tree and recording each entry's size, mode, inode, device,
//! modification time, and inode change time costs a `lstat` per entry rather
//! than a read, and any write to a file moves at least one of those. That makes
//! the stat description a stand-in for "this tree is the one I hashed last
//! time", the same description the source digest cache already keeps for
//! individual files.
//!
//! The inode change time is what carries the argument. Modification time is a
//! claim a process can make about a file: `cp -p`, `rsync --times`, and archive
//! extraction all restore a recorded mtime onto content they just wrote, and a
//! description resting on mtime alone calls that unchanged. No process can set
//! ctime, because the kernel stamps it on every write to the inode, so any of
//! those rewrites moves it. What is left is a machine whose clock is being
//! moved backwards under it, or writes going around the filesystem to the raw
//! device, neither of which any content digest survives either.
//!
//! Platforms without a reliable inode change marker fingerprint tree contents
//! instead of trusting modification times. Set `STRUO_TREE_DIGEST_CACHE=0` to
//! bypass reuse entirely.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use sha2::Digest as _;

#[cfg(unix)]
use crate::digest::{escaping_symlink_target, hex_lower, host_file_mode, utf8_path};
#[cfg(unix)]
use crate::listing::EntryStat;

const SCHEMA: &str = "struo.tree_digests.v4";

/// Cap on remembered trees, so a long-lived workspace cannot grow the file
/// without bound. Eviction is wholesale rather than least-recently-used: the
/// file is a cache, and rebuilding it costs one slow invocation.
const MAX_ENTRIES: usize = 20_000;

pub struct TreeDigestCache {
    path: PathBuf,
    entries: Mutex<BTreeMap<String, Entry>>,
    /// Answers already given during this run, so the same tree is described
    /// once however many callers ask about it.
    ///
    /// A build with a hundred locked dependencies asks about the same unpacked
    /// package from every target that depends on it, and each ask would
    /// otherwise walk it again. Nothing a build produces lands in one of these
    /// trees, and a tree that did change under a running build was already
    /// racing the reader; settling on one answer is what the persisted entries
    /// below do across runs, and this does the same within one.
    answered: Mutex<BTreeMap<String, String>>,
    dirty: AtomicBool,
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    fingerprint: String,
    digest: String,
}

impl TreeDigestCache {
    /// Open the cache stored at `path`, starting empty when it is missing or
    /// unreadable. A cache that cannot be read is not an error: it only means
    /// the next hash is computed the slow way.
    #[must_use]
    pub fn open(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| parse(&text))
            .unwrap_or_default();
        Self {
            path,
            entries: Mutex::new(entries),
            answered: Mutex::new(BTreeMap::new()),
            dirty: AtomicBool::new(false),
        }
    }

    /// Digest of the tree at `root`, computing it with `compute` only when the
    /// tree's stat description differs from the remembered one.
    ///
    /// `key` distinguishes callers that hash the same tree differently, so two
    /// digest schemes cannot read each other's answers.
    pub fn digest<F>(&self, key: &str, root: &Path, compute: F) -> std::io::Result<String>
    where
        F: FnOnce() -> std::io::Result<String>,
    {
        if !enabled() {
            return compute();
        }
        let Some(root_text) = root.to_str() else {
            return compute();
        };
        let slot = format!("{key}\u{0}{root_text}");
        if let Some(answer) = self.lock_answered().get(&slot) {
            return Ok(answer.clone());
        }
        if !cfg!(unix) {
            let digest = compute()?;
            self.remember_answer(slot, &digest);
            return Ok(digest);
        }
        // A tree that cannot be walked cannot be described, so fall through to
        // the real hash and let it report the problem.
        let Ok(fingerprint) = tree_stat_fingerprint(root) else {
            return compute();
        };
        if let Some(entry) = self.lock().get(&slot) {
            if entry.fingerprint == fingerprint {
                let digest = entry.digest.clone();
                self.remember_answer(slot, &digest);
                return Ok(digest);
            }
        }
        let digest = compute()?;
        {
            let mut entries = self.lock();
            if entries.len() >= MAX_ENTRIES {
                entries.clear();
            }
            entries.insert(
                slot.clone(),
                Entry {
                    fingerprint,
                    digest: digest.clone(),
                },
            );
        }
        self.dirty.store(true, Ordering::Relaxed);
        self.remember_answer(slot, &digest);
        Ok(digest)
    }

    fn remember_answer(&self, slot: String, digest: &str) {
        self.lock_answered().insert(slot, digest.to_string());
    }

    fn lock_answered(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.answered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Write the cache back when anything was learned. Failures are ignored
    /// for the same reason a missing file is: the cache is an optimization.
    pub fn save(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let mut entries = self.lock();
        // Several processes share one cache file, so keep what the others
        // saved since this one opened it. Answers learned here win.
        if let Some(saved) = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| parse(&text))
        {
            for (slot, entry) in saved {
                if entries.len() >= MAX_ENTRIES {
                    break;
                }
                entries.entry(slot).or_insert(entry);
            }
        }
        let mut out = String::from(SCHEMA);
        out.push('\n');
        for (slot, entry) in entries.iter() {
            // One record per line, tab separated. The slot holds a path, so
            // it can contain almost anything except a newline or a tab.
            if slot.contains('\n') || slot.contains('\t') {
                continue;
            }
            out.push_str(slot);
            out.push('\t');
            out.push_str(&entry.fingerprint);
            out.push('\t');
            out.push_str(&entry.digest);
            out.push('\n');
        }
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let temporary = self
            .path
            .with_extension(format!("tmp-{}", std::process::id()));
        if std::fs::write(&temporary, out).is_ok()
            && std::fs::rename(&temporary, &self.path).is_err()
        {
            let _ = std::fs::remove_file(&temporary);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Entry>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for TreeDigestCache {
    fn drop(&mut self) {
        self.save();
    }
}

/// Whether the stat-described shortcut is in use. Off makes every lookup a
/// full content hash, which is slower and answers only to the bytes.
fn enabled() -> bool {
    !matches!(
        std::env::var("STRUO_TREE_DIGEST_CACHE").ok().as_deref(),
        Some("0" | "false")
    )
}

fn parse(text: &str) -> Option<BTreeMap<String, Entry>> {
    let mut lines = text.lines();
    if lines.next()? != SCHEMA {
        return None;
    }
    let mut entries = BTreeMap::new();
    for line in lines {
        let mut parts = line.split('\t');
        let (Some(slot), Some(fingerprint), Some(digest), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        entries.insert(
            slot.to_string(),
            Entry {
                fingerprint: fingerprint.to_string(),
                digest: digest.to_string(),
            },
        );
    }
    Some(entries)
}

/// Describe a file or tree by its metadata, without reading contents on Unix.
/// Other platforms hash contents rather than trusting mutable timestamps.
/// Entries are visited in sorted order so the description is stable.
pub fn tree_stat_fingerprint(root: &Path) -> std::io::Result<String> {
    tree_stat_fingerprint_without(root, None)
}

/// [`tree_stat_fingerprint`] of `root`, leaving out the directory `excluded`
/// and everything below it wherever the walk reaches it, by whatever name.
/// For a tree that holds a directory whose changes the caller tracks another
/// way. Platforms that hash contents instead describe the whole tree.
pub fn tree_stat_fingerprint_without(
    root: &Path,
    excluded: Option<&Path>,
) -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let (mut hasher, unsettled) = hash_stat_tree(root, excluded, &[])?;
        if let Some(stamp) = unsettled {
            hasher.update(stamp.to_le_bytes());
        }
        Ok(hex_lower(&hasher.finalize()))
    }
    #[cfg(not(unix))]
    {
        let _ = excluded;
        content_fingerprint(root)
    }
}

/// A description of a tree that a caller can compare with a later one, even
/// when the tree changed a moment before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeStat {
    pub description: String,
    /// Whether the tree had been left alone long enough for an equal later
    /// description to prove that nothing changed in between. Otherwise a write
    /// within one tick of the file system clock can go unnoticed, and only the
    /// contents can tell.
    pub settled: bool,
}

/// Describe the tree at `root` by its metadata, without the paths in
/// `written`, which are relative to `root` and which the caller expects to
/// change. The directories that lead to them are left out as well, because
/// writing below a directory moves its timestamps.
#[cfg(unix)]
pub fn tree_stat(root: &Path, written: &[&str]) -> std::io::Result<TreeStat> {
    let mut written = written.to_vec();
    written.sort_unstable();
    let (hasher, unsettled) = hash_stat_tree(root, None, &written)?;
    Ok(TreeStat {
        description: hex_lower(&hasher.finalize()),
        settled: unsettled.is_none(),
    })
}

/// Describe the tree at `root` by its contents, without the paths in
/// `written`, which are relative to `root`. No metadata here proves that a
/// file kept its contents.
#[cfg(not(unix))]
pub fn tree_stat(root: &Path, written: &[&str]) -> std::io::Result<TreeStat> {
    Ok(TreeStat {
        description: tree_contents(root, written)?,
        settled: false,
    })
}

#[cfg(any(not(unix), test))]
fn tree_contents(root: &Path, written: &[&str]) -> std::io::Result<String> {
    fn walk(
        directory: &Path,
        parent: &str,
        written: &[&str],
        hasher: &mut sha2::Sha256,
    ) -> std::io::Result<()> {
        let mut entries = std::fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let relative = format!("{parent}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            match written_below(written, &relative) {
                Some(false) => continue,
                Some(true) => {}
                None => {
                    hasher.update(relative.as_bytes());
                    hasher.update([0, u8::from(kind.is_dir()), u8::from(kind.is_symlink())]);
                }
            }
            if kind.is_dir() {
                walk(&entry.path(), &format!("{relative}/"), written, hasher)?;
            } else if kind.is_symlink() {
                let target = std::fs::read_link(entry.path())?;
                hasher.update(target.to_string_lossy().as_bytes());
                hasher.update([0]);
            } else if kind.is_file() {
                hasher.update(entry.metadata()?.len().to_le_bytes());
                let mut file = std::fs::File::open(entry.path())?;
                let mut buffer = vec![0; 64 * 1024];
                loop {
                    let read = std::io::Read::read(&mut file, &mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                }
            }
        }
        Ok(())
    }
    let mut written = written.to_vec();
    written.sort_unstable();
    let mut hasher = sha2::Sha256::new();
    walk(root, "", &written, &mut hasher)?;
    Ok(crate::digest::hex_lower(&hasher.finalize()))
}

/// Whether the sorted paths in `written` hold something below `relative`
/// rather than `relative` itself, or `None` when they hold neither.
fn written_below(written: &[&str], relative: &str) -> Option<bool> {
    if written.is_empty() {
        return None;
    }
    if written.binary_search(&relative).is_ok() {
        return Some(false);
    }
    let below = format!("{relative}/");
    let next = written.partition_point(|path| *path < below.as_str());
    written
        .get(next)
        .is_some_and(|path| path.starts_with(&below))
        .then_some(true)
}

/// Hash the metadata of everything at `root`. Also returns a stamp when an
/// entry changed too recently for its metadata to describe it.
#[cfg(unix)]
fn hash_stat_tree(
    root: &Path,
    excluded: Option<&Path>,
    written: &[&str],
) -> std::io::Result<(sha2::Sha256, Option<u128>)> {
    use std::os::unix::fs::MetadataExt as _;

    let mut hasher = sha2::Sha256::new();
    let mut unsettled = None;
    let metadata = std::fs::metadata(root)?;
    if metadata.is_file() {
        hasher.update(b"struo.tree_stat.v3\0file\0");
        hasher.update(host_file_mode(&metadata).to_le_bytes());
        hasher.update(metadata.len().to_le_bytes());
        hasher.update(stat_change_marker(&EntryStat::from(&metadata)));
        unsettled = crate::unsettled_stamp(&metadata);
    } else {
        hasher.update(b"struo.tree_stat.v4\0");
        let walk = StatWalk {
            root,
            root_canonical: std::cell::OnceCell::new(),
            started_at: std::time::SystemTime::now(),
            excluded: excluded
                .and_then(|path| std::fs::symlink_metadata(path).ok())
                .filter(std::fs::Metadata::is_dir)
                .map(|metadata| (metadata.dev(), metadata.ino())),
            written,
        };
        hash_stat_directory(
            root,
            &walk,
            &mut String::new(),
            &mut hasher,
            0,
            &mut unsettled,
        )?;
    }
    Ok((hasher, unsettled))
}

#[cfg(any(not(unix), test))]
fn content_fingerprint(root: &Path) -> std::io::Result<String> {
    crate::host_tree_sha256_hex(root)
}

/// Guard against a symlink loop turning the walk into an infinite descent.
/// Real source trees are nowhere near this deep.
#[cfg(unix)]
const MAX_DEPTH: u32 = 64;

/// What stays the same for every directory of one stat walk.
#[cfg(unix)]
struct StatWalk<'a> {
    root: &'a Path,
    /// Resolved only when a symlink needs it: on macOS each resolution costs a
    /// `getattrlist` per path component, and most trees hold no links.
    root_canonical: std::cell::OnceCell<Option<std::path::PathBuf>>,
    started_at: std::time::SystemTime,
    /// Device and inode of a directory the walk leaves out.
    excluded: Option<(u64, u64)>,
    /// Paths below the root that the walk leaves out, sorted.
    written: &'a [&'a str],
}

// A link to an output or its parent must not put the excluded timestamps
// back into the stamp. The walk still checks siblings and the link itself.
#[cfg(unix)]
fn links_to_written_path(path: &Path, root: Option<&Path>, written: &[&str]) -> bool {
    if written.is_empty() {
        return false;
    }
    let (Some(root), Ok(resolved)) = (root, path.canonicalize()) else {
        return false;
    };
    resolved.strip_prefix(root).is_ok_and(|relative| {
        written
            .iter()
            .any(|output| relative.starts_with(output) || Path::new(output).starts_with(relative))
    })
}

#[cfg(unix)]
fn hash_stat_directory(
    directory: &Path,
    walk: &StatWalk<'_>,
    relative: &mut String,
    hasher: &mut sha2::Sha256,
    depth: u32,
    unsettled: &mut Option<u128>,
) -> std::io::Result<()> {
    let started_at = walk.started_at;
    let excluded = walk.excluded;
    if depth > MAX_DEPTH {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "tree is nested deeper than {MAX_DEPTH} at `{}`",
                directory.display()
            ),
        ));
    }
    let prefix_len = relative.len();
    for (name, metadata) in crate::listing::sorted_entries(directory)? {
        if metadata.is_dir() && excluded == Some((metadata.dev, metadata.ino)) {
            continue;
        }
        let path = directory.join(&name);
        if prefix_len != 0 {
            relative.push('/');
        }
        relative.push_str(utf8_path(Path::new(&name))?);
        if let Some(below) = written_below(walk.written, relative) {
            if below && metadata.is_dir() {
                hash_stat_directory(&path, walk, relative, hasher, depth + 1, unsettled)?;
            }
            relative.truncate(prefix_len);
            continue;
        }
        if unsettled.is_none() {
            *unsettled =
                crate::settled::unsettled_stamp_since(metadata.newest_change(), started_at);
        }
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update(metadata.mode.to_le_bytes());
        hasher.update(metadata.len.to_le_bytes());
        hasher.update(stat_change_marker(&metadata));
        if metadata.is_symlink() {
            // The link's own text is cheap and is what the content digest
            // records, so include it rather than trusting its metadata alone.
            let target_text = std::fs::read_link(&path)?;
            hasher.update(utf8_path(&target_text)?.as_bytes());
            let root_canonical = walk
                .root_canonical
                .get_or_init(|| walk.root.canonicalize().ok());
            if root_canonical.is_none() {
                *unsettled = Some(crate::settled::unique_stamp(started_at));
            }
            let target = std::fs::metadata(&path);
            let external = match root_canonical
                .as_deref()
                .map(|root| escaping_symlink_target(root, &path, &target_text))
            {
                Some(Ok(external)) => external,
                // Contents are hashed as the link's own text while its target
                // is missing, and the target appearing changes this
                // description. Both lookups have to agree: a target replaced
                // between them could be described as neither state.
                Some(Err(error))
                    if is_missing(&error) && target.as_ref().is_err_and(is_missing) =>
                {
                    None
                }
                Some(Err(_)) => {
                    *unsettled = Some(crate::settled::unique_stamp(started_at));
                    None
                }
                None => None,
            };
            // The same inode can be reached inside or outside the tree via
            // hard links, but those two cases have different content hashes.
            hasher.update([0, u8::from(external.is_some())]);
            if let Some(external) = external {
                match std::fs::metadata(external) {
                    Ok(canonical) => {
                        hasher.update(host_file_mode(&canonical).to_le_bytes());
                        hasher.update(canonical.len().to_le_bytes());
                        hasher.update(stat_change_marker(&EntryStat::from(&canonical)));
                        if unsettled.is_none() {
                            *unsettled = crate::settled::unsettled_stamp_at(&canonical, started_at);
                        }
                    }
                    Err(_) => {
                        *unsettled = Some(crate::settled::unique_stamp(started_at));
                    }
                }
            }
            let target = target
                .ok()
                .filter(|_| !links_to_written_path(&path, root_canonical.as_deref(), walk.written));
            hasher.update([u8::from(target.is_some())]);
            if let Some(target) = target {
                hasher.update(host_file_mode(&target).to_le_bytes());
                hasher.update(target.len().to_le_bytes());
                hasher.update(stat_change_marker(&EntryStat::from(&target)));
                if unsettled.is_none() {
                    *unsettled = crate::settled::unsettled_stamp_at(&target, started_at);
                }
            }
        } else if metadata.is_dir() {
            hash_stat_directory(&path, walk, relative, hasher, depth + 1, unsettled)?;
        }
        hasher.update([0]);
        relative.truncate(prefix_len);
    }
    Ok(())
}

#[cfg(unix)]
fn is_missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

/// Size of one entry's metadata marker. Fixed width so the fields cannot
/// shift into one another between platforms.
#[cfg(unix)]
const STAT_MARKER_LEN: usize = 48;

#[cfg(unix)]
fn stat_change_marker(metadata: &EntryStat) -> [u8; STAT_MARKER_LEN] {
    let mut marker = [0_u8; STAT_MARKER_LEN];
    marker[..8].copy_from_slice(&metadata.mtime.to_le_bytes());
    marker[8..16].copy_from_slice(&metadata.mtime_nsec.to_le_bytes());
    // Inode and device catch a file replaced by a different one that happens
    // to keep the same size and timestamp.
    marker[16..24].copy_from_slice(&metadata.ino.to_le_bytes());
    marker[24..32].copy_from_slice(&metadata.dev.to_le_bytes());
    // The inode change time is what makes this a description of the file
    // rather than a description of what someone claims about it. A process can
    // set mtime to any value it likes, which is how `cp -p`, `rsync --times`,
    // and archive extraction reproduce a source timestamp on new content;
    // none of them can set ctime, because the kernel stamps it on every
    // inode write. Without it, restoring an old copy of a file over a new one
    // looks like no change at all.
    marker[32..40].copy_from_slice(&metadata.ctime.to_le_bytes());
    marker[40..].copy_from_slice(&metadata.ctime_nsec.to_le_bytes());
    marker
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_by_contents_leaves_out_only_what_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = tmp.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("a/kept.txt", "0");
        write("a-b.txt", "0");
        let describe = || tree_contents(tmp.path(), &["a/made", "a/out.txt"]).unwrap();
        let before = describe();
        write("a/made/x.txt", "1");
        write("a/out.txt", "1");
        assert_eq!(describe(), before);
        for path in ["a/kept.txt", "a-b.txt", "a/made.txt"] {
            write(path, "1");
            assert_ne!(describe(), before, "{path}");
            write(path, "0");
        }
    }

    #[test]
    fn written_paths_are_found_beside_names_that_sort_between_them() {
        let written = ["a", "a-b", "a/c", "d/e"];
        assert_eq!(written_below(&written, "a"), Some(false));
        assert_eq!(written_below(&["a-b", "a/c"], "a"), Some(true));
        assert_eq!(written_below(&written, "d"), Some(true));
        assert_eq!(written_below(&written, "a.txt"), None);
        assert_eq!(written_below(&written, "d/e/f"), None);
    }

    #[cfg(unix)]
    #[test]
    fn settled_file_digests_survive_reopening_but_not_same_length_rewrites() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("compiler");
        let path = tmp.path().join("cache");
        std::fs::write(&file, "first").unwrap();
        let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let cache = TreeDigestCache::open(path.clone());
        assert_eq!(
            cache
                .digest("file", &file, || std::fs::read_to_string(&file))
                .unwrap(),
            "first"
        );
        let cache = next_run(cache, &path);
        assert_eq!(
            cache
                .digest("file", &file, || panic!("unchanged file must be reused"))
                .unwrap(),
            "first"
        );
        std::fs::write(&file, "other").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let cache = next_run(cache, &path);
        assert_eq!(
            cache
                .digest("file", &file, || std::fs::read_to_string(&file))
                .unwrap(),
            "other"
        );
        std::fs::write(&file, "third").unwrap();
        assert_eq!(
            next_run(cache, &path)
                .digest("file", &file, || std::fs::read_to_string(&file))
                .unwrap(),
            "third"
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_digests_follow_replaced_symlink_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("first");
        let second = tmp.path().join("second");
        let link = tmp.path().join("compiler");
        let path = tmp.path().join("cache");
        std::fs::write(&first, "first").unwrap();
        std::fs::write(&second, "other").unwrap();
        std::os::unix::fs::symlink(&first, &link).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let cache = TreeDigestCache::open(path.clone());
        assert_eq!(
            cache
                .digest("file", &link, || std::fs::read_to_string(&link))
                .unwrap(),
            "first"
        );
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&second, &link).unwrap();
        assert_eq!(
            next_run(cache, &path)
                .digest("file", &link, || std::fs::read_to_string(&link))
                .unwrap(),
            "other"
        );
    }

    #[cfg(not(unix))]
    #[test]
    fn reopened_caches_rehash_contents_instead_of_reusing_restored_timestamps() {
        let tmp = tempfile::tempdir().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir(&tree).unwrap();
        let path = tree.join("source");
        let cache_path = tmp.path().join("cache");
        std::fs::write(&path, b"aaaa").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let cache = TreeDigestCache::open(cache_path.clone());
        let before = cache
            .digest("host-tree", &tree, || crate::host_tree_sha256_hex(&tree))
            .unwrap();
        assert_eq!(
            cache
                .digest("host-tree", &tree, || panic!("reuse within this run"))
                .unwrap(),
            before
        );
        drop(cache);
        std::fs::write(&path, b"bbbb").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let cache = TreeDigestCache::open(cache_path);
        let after = cache
            .digest("host-tree", &tree, || crate::host_tree_sha256_hex(&tree))
            .unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn content_fallback_detects_same_length_rewrites_with_restored_timestamps() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("source");
        std::fs::write(&path, b"aaaa").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let before = content_fingerprint(tmp.path()).unwrap();
        std::fs::write(&path, b"bbbb").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified
        );
        assert_ne!(content_fingerprint(tmp.path()).unwrap(), before);
    }

    #[test]
    fn reuses_a_digest_while_the_tree_is_untouched() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let cache = TreeDigestCache::open(tmp.path().join("cache"));

        let first = cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();
        let second = cache
            .digest("test", &tree, || panic!("should not recompute"))
            .unwrap();

        assert_eq!(first, "computed-1");
        assert_eq!(second, "computed-1");
    }

    /// Reopen the cache from disk, standing in for the next invocation. Within
    /// one invocation a tree is described once; noticing a change is the next
    /// invocation's job, and that is what the persisted entries are for.
    fn next_run(cache: TreeDigestCache, path: &std::path::Path) -> TreeDigestCache {
        cache.save();
        drop(cache);
        TreeDigestCache::open(path.to_path_buf())
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_processes_keep_each_others_answers() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (first_tree, second_tree) = (tmp.path().join("first"), tmp.path().join("second"));
        for tree in [&first_tree, &second_tree] {
            std::fs::create_dir_all(tree).unwrap();
            std::fs::write(tree.join("a.txt"), b"a").unwrap();
        }
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let path = tmp.path().join("cache");
        let first = TreeDigestCache::open(path.clone());
        let second = TreeDigestCache::open(path.clone());
        first
            .digest("test", &first_tree, || Ok("first".to_string()))
            .unwrap();
        second
            .digest("test", &second_tree, || Ok("second".to_string()))
            .unwrap();
        first.save();
        second.save();

        let reopened = TreeDigestCache::open(path);
        let recompute = || Ok("recomputed".to_string());
        assert_eq!(
            reopened.digest("test", &first_tree, recompute).unwrap(),
            "first"
        );
        assert_eq!(
            reopened.digest("test", &second_tree, recompute).unwrap(),
            "second"
        );
    }

    #[test]
    fn recomputes_after_a_content_change() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();

        std::fs::write(tree.join("a.txt"), b"changed and longer").unwrap();
        let after = next_run(cache, &path)
            .digest("test", &tree, || Ok("computed-2".to_string()))
            .unwrap();

        assert_eq!(after, "computed-2");
    }

    #[cfg(unix)]
    #[test]
    fn recomputes_after_an_external_symlink_target_changes() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tmp.path().join("LICENSE"), b"a").unwrap();
        std::os::unix::fs::symlink("../LICENSE", tree.join("LICENSE")).unwrap();
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();

        std::fs::write(tmp.path().join("LICENSE"), b"changed and longer").unwrap();
        let after = next_run(cache, &path)
            .digest("test", &tree, || Ok("computed-2".to_string()))
            .unwrap();

        assert_eq!(after, "computed-2");
    }

    #[cfg(unix)]
    #[test]
    fn missing_symlink_target_is_described_until_it_appears() {
        let tmp = tempfile::tempdir().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir(&tree).unwrap();
        std::os::unix::fs::symlink("../missing", tree.join("link")).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);

        let missing = tree_stat_fingerprint(&tree).unwrap();
        assert_eq!(missing, tree_stat_fingerprint(&tree).unwrap());

        std::fs::write(tmp.path().join("missing"), b"external").unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        assert_ne!(missing, tree_stat_fingerprint(&tree).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn unresolvable_symlink_does_not_produce_a_reusable_fingerprint() {
        let tree = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("link", tree.path().join("link")).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);

        let first = tree_stat_fingerprint(tree.path()).unwrap();
        assert_ne!(first, tree_stat_fingerprint(tree.path()).unwrap());
        assert!(crate::host_tree_sha256_hex(tree.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn revalidates_when_a_symlink_chain_crosses_the_tree_boundary() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let tree = tmp.path().join("tree");
        let outside = tmp.path().join("outside");
        let redirect = tmp.path().join("redirect");
        std::fs::create_dir(&tree).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(tree.join("payload"), b"same inode").unwrap();
        std::fs::hard_link(tree.join("payload"), outside.join("payload")).unwrap();
        symlink(&tree, &redirect).unwrap();
        symlink(redirect.join("payload"), tree.join("link")).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        let hash = || crate::host_tree_sha256_hex(&tree);
        let before = cache.digest("host-tree", &tree, hash).unwrap();

        std::fs::remove_file(&redirect).unwrap();
        symlink(&outside, &redirect).unwrap();
        let after = hash().unwrap();
        assert_ne!(before, after);
        assert_eq!(
            next_run(cache, &path)
                .digest("host-tree", &tree, hash)
                .unwrap(),
            after
        );
    }

    #[cfg(unix)]
    #[test]
    fn revalidates_when_retargeting_the_root_makes_a_link_external() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("first");
        let second = tmp.path().join("second");
        let root = tmp.path().join("root");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        std::fs::write(first.join("payload"), b"same inode").unwrap();
        symlink(first.join("payload"), first.join("link")).unwrap();
        for name in ["payload", "link"] {
            std::fs::hard_link(first.join(name), second.join(name)).unwrap();
        }
        symlink(&first, &root).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        let hash = || crate::host_tree_sha256_hex(&root);
        let before = cache.digest("host-tree", &root, hash).unwrap();

        std::fs::remove_file(&root).unwrap();
        symlink(&second, &root).unwrap();
        let after = hash().unwrap();
        assert_ne!(before, after);
        assert_eq!(
            next_run(cache, &path)
                .digest("host-tree", &root, hash)
                .unwrap(),
            after
        );
    }

    #[cfg(unix)]
    #[test]
    fn excluded_directory_is_left_out_under_any_name_and_only_that_directory() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let tree = tmp.path().join("tree");
        let state = tree.join("state");
        let namesake = tree.join("nested/state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&namesake).unwrap();
        std::fs::write(tree.join("source"), b"source").unwrap();
        let alias = tmp.path().join("alias");
        symlink(&tree, &alias).unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let describe = |root: &Path| tree_stat_fingerprint_without(root, Some(&state)).unwrap();
        let before = describe(&tree);
        let through_alias = describe(&alias);
        assert_ne!(before, tree_stat_fingerprint(&tree).unwrap());

        std::fs::write(state.join("written"), b"state").unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        assert_eq!(describe(&tree), before);
        assert_eq!(describe(&alias), through_alias);

        std::fs::write(namesake.join("written"), b"not state").unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let after_namesake = describe(&tree);
        assert_ne!(after_namesake, before);

        std::fs::write(tree.join("source"), b"edited").unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        assert_ne!(describe(&tree), after_namesake);
    }

    #[test]
    fn recomputes_after_a_file_appears_or_disappears() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();

        std::fs::write(tree.join("b.txt"), b"b").unwrap();
        let cache = next_run(cache, &path);
        let after = cache
            .digest("test", &tree, || Ok("computed-2".to_string()))
            .unwrap();

        assert_eq!(after, "computed-2");

        std::fs::remove_file(tree.join("a.txt")).unwrap();
        let after = next_run(cache, &path)
            .digest("test", &tree, || Ok("computed-3".to_string()))
            .unwrap();
        assert_eq!(after, "computed-3");
    }

    /// The cost of asking struo: a tree rewritten while a build is reading it
    /// keeps the answer the build already gave. Every reader in that build
    /// then agrees, rather than some seeing the tree before the write and
    /// some after, and the next invocation sees the new tree.
    #[test]
    fn one_run_describes_a_tree_struo_even_if_it_changes_underneath() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let cache = TreeDigestCache::open(tmp.path().join("cache"));
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();

        std::fs::write(tree.join("a.txt"), b"changed and longer").unwrap();

        assert_eq!(
            cache
                .digest("test", &tree, || Ok("computed-2".to_string()))
                .unwrap(),
            "computed-1"
        );
    }

    /// The case a modification-time description gets wrong: content replaced
    /// with a different revision of the same length, carrying the timestamp it
    /// had before. This is what `cp -p`, `rsync --times`, and unpacking an
    /// archive over a working copy all do.
    #[test]
    fn recomputes_after_a_rewrite_that_restores_the_timestamp() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        let file = tree.join("a.txt");
        std::fs::write(&file, b"aaaa").unwrap();
        let original = std::fs::metadata(&file).unwrap().modified().unwrap();
        let path = tmp.path().join("cache");
        let cache = TreeDigestCache::open(path.clone());
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();

        std::fs::write(&file, b"bbbb").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(original))
            .unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            original,
            "the rewrite must present the original modification time"
        );

        let after = next_run(cache, &path)
            .digest("test", &tree, || Ok("computed-2".to_string()))
            .unwrap();

        assert_eq!(after, "computed-2");
    }

    #[test]
    fn keeps_digests_of_different_schemes_apart() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        let cache = TreeDigestCache::open(tmp.path().join("cache"));

        let one = cache
            .digest("scheme-a", &tree, || Ok("a".to_string()))
            .unwrap();
        let two = cache
            .digest("scheme-b", &tree, || Ok("b".to_string()))
            .unwrap();

        assert_eq!((one.as_str(), two.as_str()), ("a", "b"));
    }

    #[cfg(unix)]
    #[test]
    fn survives_a_round_trip_through_the_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let tree = tmp.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        std::thread::sleep(crate::SETTLE_WINDOW * 2);
        let path = tmp.path().join("cache");

        let cache = TreeDigestCache::open(path.clone());
        cache
            .digest("test", &tree, || Ok("computed-1".to_string()))
            .unwrap();
        cache.save();
        drop(cache);

        let reopened = TreeDigestCache::open(path);
        let reused = reopened
            .digest("test", &tree, || panic!("should not recompute"))
            .unwrap();

        assert_eq!(reused, "computed-1");
    }
}
