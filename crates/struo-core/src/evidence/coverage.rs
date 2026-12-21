//! What a findings record covers, computed from Git objects.
//!
//! `covered` is a pruned Merkle digest of the workspace tree outside the
//! excluded directories. It reads only the workspace root and the
//! directories above an exclusion, so recomputing it does not grow with the
//! repository.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// The most changed paths a stale record lists.
pub const CHANGED_PATHS_LIMIT: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct About {
    /// Workspace-relative directories the review does not cover, sorted, none
    /// inside another.
    pub excluded: Vec<Exclusion>,
    /// The workspace root tree at the record's revision.
    pub root: GitObject,
    /// The pruned digest of everything outside `excluded`.
    pub covered: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Exclusion {
    pub path: String,
    /// The target whose source root the directory is.
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitObject {
    pub format: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale {
        /// Workspace-relative changed paths, or `None` when the record's
        /// revision is not in this repository.
        #[serde(skip_serializing_if = "Option::is_none")]
        changed: Option<ChangedPaths>,
    },
    Unknown {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ChangedPaths {
    pub paths: Vec<String>,
    pub more: bool,
}

/// The Git repository that holds a Struo workspace.
#[derive(Debug, Clone)]
pub struct Repository {
    workspace: PathBuf,
    /// The workspace root inside the repository, without a trailing slash.
    prefix: String,
    object_format: String,
    /// Set when Git cannot be stopped from fetching missing objects.
    lazy_fetch_unsafe: bool,
}

#[derive(Debug, Clone)]
struct TreeEntry {
    mode: String,
    is_tree: bool,
    id: String,
    name: Vec<u8>,
}

impl Repository {
    /// Opens the repository holding `workspace`, refusing workspaces that are
    /// not in Git or that lie inside a submodule.
    pub fn open(workspace: &Path) -> Result<Self> {
        let probe = Command::new("git")
            .current_dir(workspace)
            .args([
                "rev-parse",
                "--show-prefix",
                "--show-superproject-working-tree",
            ])
            .output()
            .context("running git")?;
        if !probe.status.success() {
            bail!(
                "`{}` is not in a Git repository; findings evidence records what Git commits a review covered",
                workspace.display()
            );
        }
        let stdout = String::from_utf8(probe.stdout).context("git printed a non-UTF-8 prefix")?;
        let mut lines = stdout.lines();
        let prefix = lines
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string();
        if lines
            .next()
            .is_some_and(|superproject| !superproject.is_empty())
        {
            bail!(
                "the workspace lies inside a Git submodule; record evidence from the superproject"
            );
        }
        let mut repository = Self {
            workspace: workspace.to_path_buf(),
            prefix,
            object_format: String::new(),
            lazy_fetch_unsafe: false,
        };
        repository.object_format = repository
            .stdout(&["rev-parse", "--show-object-format"])?
            .unwrap_or_else(|| "sha1".to_string());
        repository.lazy_fetch_unsafe =
            repository.is_partial_clone()? && !repository.git_disables_lazy_fetch()?;
        Ok(repository)
    }

    pub fn workspace_prefix(&self) -> &str {
        &self.prefix
    }

    pub fn object_format(&self) -> &str {
        &self.object_format
    }

    /// The full commit id `revision` names, or `None` when it is not here.
    pub fn resolve_commit(&self, revision: &str) -> Result<Option<String>> {
        self.stdout(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])
    }

    pub fn head(&self) -> Result<String> {
        self.resolve_commit("HEAD")?
            .context("the repository has no HEAD commit")
    }

    /// Why the working tree differs from `HEAD`, or `None` when it matches.
    pub fn dirty_reason(&self) -> Result<Option<String>> {
        if let Some(first) = self
            .first_line(&["status", "--porcelain", "--untracked-files=all"], |_| {
                true
            })?
        {
            return Ok(Some(format!(
                "the working tree has uncommitted or untracked changes, such as `{}`",
                first.get(3..).unwrap_or(&first)
            )));
        }
        if let Some(line) = self.first_line(&["ls-files", "-v"], |line| {
            line.starts_with('S') || line.chars().next().is_some_and(char::is_lowercase)
        })? {
            return Ok(Some(format!(
                "`{}` is marked skip-worktree or assume-unchanged, so Git may hide edits to it",
                line.get(2..).unwrap_or(&line)
            )));
        }
        Ok(None)
    }

    /// The first line Git prints for `args` that `wanted` accepts, reading
    /// as Git prints and stopping there, so a large listing stays out of
    /// memory.
    fn first_line(&self, args: &[&str], wanted: impl Fn(&str) -> bool) -> Result<Option<String>> {
        // Nobody reads stderr while stdout streams, so Git could block on a
        // full stderr pipe; a failure reruns the command for its message.
        let mut child = Command::new("git")
            .current_dir(&self.workspace)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("running git {}", args.join(" ")))?;
        let reader = BufReader::new(child.stdout.take().context("git stdout")?);
        let mut found = Ok(None);
        for line in reader.lines() {
            match line {
                Ok(line) if wanted(&line) => {
                    found = Ok(Some(line));
                    break;
                }
                Ok(_) => {}
                Err(error) => {
                    found = Err(error);
                    break;
                }
            }
        }
        if !matches!(found, Ok(None)) {
            let _ = child.kill();
            let _ = child.wait();
            return found.with_context(|| format!("reading git {}", args.join(" ")));
        }
        if !child.wait()?.success() {
            self.git(args)?;
            bail!("git {} failed", args.join(" "));
        }
        Ok(None)
    }

    /// Workspace-relative paths of the files tracked at `HEAD`.
    pub fn tracked_files(&self) -> Result<Vec<String>> {
        let output = self.git(&["ls-files", "-z", "--", "."])?;
        Ok(String::from_utf8_lossy(&output)
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Workspace-relative paths of the symbolic links tracked at `HEAD`.
    pub fn tracked_symlinks(&self) -> Result<Vec<String>> {
        let output = self.git(&["ls-files", "-s", "-z", "--", "."])?;
        Ok(String::from_utf8_lossy(&output)
            .split('\0')
            .filter_map(|entry| {
                let (meta, path) = entry.split_once('\t')?;
                meta.starts_with("120000 ").then(|| path.to_string())
            })
            .collect())
    }

    /// Whether `path` is a directory in the workspace tree at `commit`.
    pub fn is_directory(&self, commit: &str, path: &str) -> Result<bool> {
        let spec = format!("{commit}:{}", self.repository_path(path));
        Ok(self.stdout(&["cat-file", "-t", &spec])?.as_deref() == Some("tree"))
    }

    /// Computes what a review at `commit` covers outside `excluded`.
    pub fn about(&self, commit: &str, excluded: Vec<Exclusion>) -> Result<About> {
        self.recompute_about(commit, excluded)?
            .with_context(|| format!("objects under `{commit}` are missing from this repository"))
    }

    /// The `About` Struo computes at `commit` for `excluded`, or `None` when
    /// a needed object is missing.
    pub fn recompute_about(&self, commit: &str, excluded: Vec<Exclusion>) -> Result<Option<About>> {
        let excluded = normalize_exclusions(excluded)?;
        let Some(root) = self.workspace_tree(commit)? else {
            return Ok(None);
        };
        let Some(covered) = self.covered(commit, &excluded)? else {
            return Ok(None);
        };
        Ok(Some(About {
            excluded,
            root: GitObject {
                format: self.object_format.clone(),
                id: root,
            },
            covered,
        }))
    }

    /// The pruned digest at `commit`, or `None` when a needed object is
    /// missing, as in a shallow or partial clone.
    pub fn covered(&self, commit: &str, excluded: &[Exclusion]) -> Result<Option<String>> {
        if self.lazy_fetch_unsafe {
            return Ok(None);
        }
        let Some(root) = self.workspace_tree(commit)? else {
            return Ok(None);
        };
        let mut trie = Trie::default();
        for exclusion in excluded {
            trie.insert(exclusion.path.split('/'));
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"struo.covered.v1\0");
        hasher.update(self.object_format.as_bytes());
        hasher.update(b"\0");
        if !self.digest_tree(&root, &trie, &mut hasher)? {
            return Ok(None);
        }
        Ok(Some(format!("blake3:{}", hasher.finalize().to_hex())))
    }

    /// Paths that changed between `from` and `to` outside `excluded`, or
    /// `None` when `from` is not in this repository.
    pub fn changed_paths(
        &self,
        from: &str,
        to: &str,
        excluded: &[Exclusion],
    ) -> Result<Option<ChangedPaths>> {
        let (Some(from), Some(to)) = (self.resolve_commit(from)?, self.resolve_commit(to)?) else {
            return Ok(None);
        };
        let pathspec = format!(":(top,literal){}", self.prefix);
        // A large change lists many paths, so read them as Git prints them
        // and stop once the limit is reached.
        let mut child = Command::new("git")
            .current_dir(&self.workspace)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "diff-tree",
                "-r",
                "--no-renames",
                "--name-only",
                "-z",
                &from,
                &to,
                "--",
                &pathspec,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("running git diff-tree")?;
        let mut reader = BufReader::new(child.stdout.take().context("git diff-tree stdout")?);
        let mut paths = Vec::new();
        let mut more = false;
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\0', &mut raw) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error).context("reading git diff-tree output");
                }
            }
            if raw.last() == Some(&b'\0') {
                raw.pop();
            }
            let raw = String::from_utf8_lossy(&raw);
            let Some(path) = self.workspace_path(&raw) else {
                continue;
            };
            if excluded
                .iter()
                .any(|exclusion| is_under(path, &exclusion.path))
            {
                continue;
            }
            if paths.len() == CHANGED_PATHS_LIMIT {
                more = true;
                break;
            }
            paths.push(path.to_string());
        }
        if more {
            let _ = child.kill();
            let _ = child.wait();
        } else if !child.wait()?.success() {
            return Ok(None);
        }
        Ok(Some(ChangedPaths { paths, more }))
    }

    fn workspace_tree(&self, commit: &str) -> Result<Option<String>> {
        let spec = if self.prefix.is_empty() {
            format!("{commit}^{{tree}}")
        } else {
            format!("{commit}:{}", self.prefix)
        };
        self.stdout(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ])
    }

    /// Feeds the pruned digest of `tree` to `hasher`; `false` when an object
    /// is missing.
    fn digest_tree(
        &self,
        tree: &str,
        excluded: &Trie,
        hasher: &mut blake3::Hasher,
    ) -> Result<bool> {
        let Some(entries) = self.ls_tree(tree)? else {
            return Ok(false);
        };
        for entry in entries {
            let child = std::str::from_utf8(&entry.name)
                .ok()
                .and_then(|name| excluded.children.get(name));
            hasher.update(&(entry.name.len() as u64).to_le_bytes());
            hasher.update(&entry.name);
            match child {
                // Excluded directories contribute their name and kind only,
                // so `covered` determines `excluded`.
                Some(child) if child.terminal => {
                    hasher.update(b"x");
                    hasher.update(if entry.is_tree { b"t" } else { b"f" });
                }
                Some(child) if entry.is_tree => {
                    hasher.update(b"a");
                    let mut nested = blake3::Hasher::new();
                    if !self.digest_tree(&entry.id, child, &mut nested)? {
                        return Ok(false);
                    }
                    hasher.update(nested.finalize().as_bytes());
                }
                _ => {
                    hasher.update(b"n");
                    hasher.update(entry.mode.as_bytes());
                    hasher.update(b" ");
                    hasher.update(entry.id.as_bytes());
                }
            }
        }
        Ok(true)
    }

    fn ls_tree(&self, tree: &str) -> Result<Option<Vec<TreeEntry>>> {
        // Without `--full-tree`, ls-tree run from a subdirectory lists only
        // entries under that directory.
        let output = self.run(&["ls-tree", "--full-tree", "-z", tree])?;
        if !output.status.success() {
            return Ok(None);
        }
        let mut entries = Vec::new();
        for record in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
        {
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .context("malformed git ls-tree output")?;
            let header =
                std::str::from_utf8(&record[..tab]).context("malformed git ls-tree output")?;
            let mut fields = header.split(' ');
            let (Some(mode), Some(kind), Some(id)) = (fields.next(), fields.next(), fields.next())
            else {
                bail!("malformed git ls-tree output");
            };
            entries.push(TreeEntry {
                mode: mode.to_string(),
                is_tree: kind == "tree",
                id: id.to_string(),
                name: record[tab + 1..].to_vec(),
            });
        }
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(Some(entries))
    }

    fn is_partial_clone(&self) -> Result<bool> {
        if self
            .stdout(&["config", "--get", "extensions.partialClone"])?
            .is_some()
        {
            return Ok(true);
        }
        let promisors = self
            .stdout(&["config", "--get-regexp", r"^remote\..*\.promisor$"])?
            .unwrap_or_default();
        Ok(promisors.lines().any(|line| line.ends_with(" true")))
    }

    /// Whether this Git honors `GIT_NO_LAZY_FETCH`, added in Git 2.45.
    fn git_disables_lazy_fetch(&self) -> Result<bool> {
        let version = self.stdout(&["version"])?.unwrap_or_default();
        let mut numbers = version
            .trim_start_matches("git version ")
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse::<u32>()
                    .unwrap_or(0)
            });
        Ok((numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) >= (2, 45))
    }

    fn repository_path(&self, path: &str) -> String {
        match (self.prefix.is_empty(), path.is_empty()) {
            (true, _) => path.to_string(),
            (false, true) => self.prefix.clone(),
            (false, false) => format!("{}/{path}", self.prefix),
        }
    }

    fn workspace_path<'a>(&self, path: &'a str) -> Option<&'a str> {
        if path.is_empty() {
            return None;
        }
        if self.prefix.is_empty() {
            return Some(path);
        }
        path.strip_prefix(self.prefix.as_str())?.strip_prefix('/')
    }

    fn stdout(&self, args: &[&str]) -> Result<Option<String>> {
        let output = self.run(args)?;
        if !output.status.success() {
            return Ok(None);
        }
        let stdout = String::from_utf8(output.stdout).context("git printed non-UTF-8 output")?;
        let trimmed = stdout.trim_end();
        Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.run(args)?;
        if !output.status.success() {
            bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(output.stdout)
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Command::new("git")
            .current_dir(&self.workspace)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output()
            .with_context(|| format!("running git {}", args.first().unwrap_or(&"")))
    }
}

/// Computes freshness for many records at one query revision, sharing the
/// `covered` computation between records with the same exclusions.
pub struct FreshnessCheck<'a> {
    repository: &'a Repository,
    query: Option<String>,
    query_root: Option<String>,
    covered: HashMap<Vec<Exclusion>, Option<String>>,
}

impl<'a> FreshnessCheck<'a> {
    pub fn new(repository: &'a Repository, revision: &str) -> Result<Self> {
        let query = repository.resolve_commit(revision)?;
        let query_root = match &query {
            Some(commit) => repository.workspace_tree(commit)?,
            None => None,
        };
        Ok(Self {
            repository,
            query,
            query_root,
            covered: HashMap::new(),
        })
    }

    pub fn query_commit(&self) -> Option<&str> {
        self.query.as_deref()
    }

    /// Whether `about` still describes the code at the query revision.
    /// `root_computed` says whether Struo computed `about.root` itself; only
    /// then does a matching root prove freshness.
    pub fn freshness(&mut self, about: &About, root_computed: bool) -> Result<Freshness> {
        let Some(query) = self.query.clone() else {
            return Ok(Freshness::Unknown {
                reason: "query_revision_missing".to_string(),
            });
        };
        if about.root.format != self.repository.object_format {
            return Ok(Freshness::Unknown {
                reason: "object_format_differs".to_string(),
            });
        }
        if root_computed && self.query_root.as_deref() == Some(about.root.id.as_str()) {
            return Ok(Freshness::Fresh);
        }
        let covered = if let Some(covered) = self.covered.get(&about.excluded) {
            covered.clone()
        } else {
            let covered = self.repository.covered(&query, &about.excluded)?;
            self.covered.insert(about.excluded.clone(), covered.clone());
            covered
        };
        match covered {
            None => Ok(Freshness::Unknown {
                reason: "objects_missing".to_string(),
            }),
            Some(covered) if covered == about.covered => Ok(Freshness::Fresh),
            // Listing changed paths runs `git diff-tree`, so callers ask for
            // it only for the records they show.
            Some(_) => Ok(Freshness::Stale { changed: None }),
        }
    }

    /// Fills in the changed paths of a stale `freshness` for a record with
    /// `about` at `revision`.
    pub fn list_changes(
        &self,
        freshness: &mut Freshness,
        about: &About,
        revision: &str,
    ) -> Result<()> {
        if let (Freshness::Stale { changed }, Some(query)) = (freshness, &self.query) {
            *changed = self
                .repository
                .changed_paths(revision, query, &about.excluded)?;
        }
        Ok(())
    }
}

/// Sorts exclusions and drops any inside another, rejecting paths that are
/// empty, absolute, or not plain UTF-8 workspace paths.
pub fn normalize_exclusions(mut excluded: Vec<Exclusion>) -> Result<Vec<Exclusion>> {
    for exclusion in &excluded {
        let path = exclusion.path.as_str();
        if path.is_empty()
            || path.starts_with('/')
            || path.ends_with('/')
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            bail!("excluded path `{path}` is not a normalized workspace-relative directory");
        }
    }
    excluded.sort();
    excluded.dedup_by(|later, earlier| later.path == earlier.path);
    let mut kept: Vec<Exclusion> = Vec::with_capacity(excluded.len());
    for exclusion in excluded {
        if !kept
            .iter()
            .any(|outer| is_under(&exclusion.path, &outer.path))
        {
            kept.push(exclusion);
        }
    }
    Ok(kept)
}

/// Whether `normalize_exclusions` would leave `excluded` unchanged.
pub fn exclusions_are_normalized(excluded: &[Exclusion]) -> bool {
    normalize_exclusions(excluded.to_vec()).is_ok_and(|normalized| normalized == excluded)
}

fn is_under(path: &str, directory: &str) -> bool {
    path == directory
        || path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Default)]
struct Trie {
    terminal: bool,
    children: BTreeMap<String, Trie>,
}

impl Trie {
    fn insert<'a>(&mut self, parts: impl Iterator<Item = &'a str>) {
        let mut node = self;
        for part in parts {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.terminal = true;
    }
}

#[cfg(test)]
mod tests;
