//! The Git state of a checkout, named the same way wherever Git keeps it.
//!
//! A command can report reading files such as `HEAD`. A plain checkout holds
//! them in its own `.git` directory. A linked worktree keeps them in the
//! repository it came from, and a workspace below the repository root has them
//! above itself. Calling the file `.git/HEAD` in each case lets a result
//! recorded in one checkout be compared with the state of another.

use std::path::{Path, PathBuf};

use crate::access_trace::normalize;

const GIT: &str = ".git";

struct GitDirectories {
    /// Holds what belongs to one checkout, such as `HEAD`.
    own: PathBuf,
    /// Holds what every worktree shares, such as branches.
    shared: PathBuf,
}

impl GitDirectories {
    /// `None` when the workspace has no repository, or holds it itself.
    fn outside(workspace: &Path) -> Option<Self> {
        let dot_git = workspace
            .ancestors()
            .map(|directory| directory.join(GIT))
            .find(|path| path.exists())?;
        let own = if dot_git.is_dir() {
            if dot_git.parent() == Some(workspace) {
                return None;
            }
            dot_git
        } else {
            let pointer = std::fs::read_to_string(&dot_git).ok()?;
            normalize(
                &dot_git
                    .parent()?
                    .join(pointer.strip_prefix("gitdir:")?.trim()),
            )
        };
        let shared = std::fs::read_to_string(own.join("commondir")).map_or_else(
            |_| own.clone(),
            |common| normalize(&own.join(common.trim())),
        );
        Some(Self { own, shared })
    }

    fn resolve(&self, name: &str) -> PathBuf {
        let shared = self.shared.join(name);
        let own = self.own.join(name);
        if !own.exists() && shared.exists() {
            shared
        } else {
            own
        }
    }
}

/// The name of `path`, a file outside the workspace, in a record that is
/// compared on other computers: the home directory is spelled with a marker.
#[must_use]
pub fn outside_name(path: &Path) -> Option<String> {
    Some(crate::portable_tool_value(path.to_str()?))
}

/// Whether `name` is a source outside the workspace, from [`outside_name`].
#[must_use]
pub fn is_outside_name(name: &str) -> bool {
    name.starts_with("{{struo.") || Path::new(name).is_absolute()
}

/// Where the source a record calls `relative` is on disk.
#[must_use]
pub fn source_path(workspace: &Path, relative: &str) -> PathBuf {
    if is_outside_name(relative) {
        return PathBuf::from(crate::resolve_execution_value(relative, workspace));
    }
    relative
        .strip_prefix(".git/")
        .and_then(|name| Some(GitDirectories::outside(workspace)?.resolve(name)))
        .unwrap_or_else(|| workspace.join(relative))
}

/// The workspace-relative name of `path`, a file outside the workspace that
/// holds its Git state.
#[must_use]
pub fn repository_state_name(workspace: &Path, path: &Path) -> Option<String> {
    let directories = GitDirectories::outside(workspace)?;
    let name = [&directories.own, &directories.shared]
        .into_iter()
        .find_map(|directory| {
            path.strip_prefix(directory)
                .ok()
                .map(Path::to_path_buf)
                .or_else(|| {
                    let directory = directory.canonicalize().ok()?;
                    path.strip_prefix(directory).ok().map(Path::to_path_buf)
                })
        })?;
    let name = name.to_str()?.replace('\\', "/");
    if name.is_empty() {
        return None;
    }
    // Another worktree's `HEAD` is not this checkout's.
    let resolved = directories.resolve(&name);
    let same = resolved == path
        || matches!((resolved.canonicalize(), path.canonicalize()), (Ok(left), Ok(right)) if left == right);
    same.then(|| format!("{GIT}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_worktree_names_its_own_head_and_the_shared_branches() {
        let root = tempfile::tempdir().unwrap();
        let git = root.path().join("main/.git");
        let own = git.join("worktrees/linked");
        let linked = root.path().join("linked");
        write(&git.join("HEAD"), "main");
        write(&git.join("refs/heads/topic"), "commit");
        write(&own.join("HEAD"), "linked");
        write(&own.join("commondir"), "../..\n");
        write(
            &linked.join(".git"),
            &format!("gitdir: {}\n", own.display()),
        );

        for (path, name) in [
            (own.join("HEAD"), ".git/HEAD"),
            (git.join("refs/heads/topic"), ".git/refs/heads/topic"),
        ] {
            assert_eq!(repository_state_name(&linked, &path).as_deref(), Some(name));
            assert_eq!(source_path(&linked, name), path);
        }
        assert_eq!(repository_state_name(&linked, &git.join("HEAD")), None);
        assert_eq!(
            repository_state_name(&linked, Path::new("/etc/hosts")),
            None
        );
    }

    #[test]
    fn a_file_outside_the_workspace_keeps_its_place_below_the_home_directory() {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        let path = Path::new(&home).join("notes.txt");
        let name = outside_name(&path).unwrap();
        assert!(name.starts_with("{{struo.home}}"), "{name}");
        assert!(is_outside_name(&name));
        assert_eq!(source_path(Path::new("/w"), &name), path);
        assert!(!is_outside_name("src/lib.rs"));
    }

    #[test]
    fn a_workspace_below_the_repository_root_names_the_state_above_it() {
        let root = tempfile::tempdir().unwrap();
        let head = root.path().join(".git/HEAD");
        write(&head, "main");
        let workspace = root.path().join("apps/one");
        std::fs::create_dir_all(&workspace).unwrap();

        assert_eq!(
            repository_state_name(&workspace, &head).as_deref(),
            Some(".git/HEAD")
        );
        assert_eq!(source_path(&workspace, ".git/HEAD"), head);
        assert_eq!(source_path(root.path(), ".git/HEAD"), head);
        assert_eq!(source_path(&workspace, "src/a"), workspace.join("src/a"));
    }
}
