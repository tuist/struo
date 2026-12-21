//! The Git operations a run needs: worktrees for steps, commits Struo
//! authors from an agent's output, and the checks that keep agent commits
//! from escaping their tree.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

/// The trailer that marks every commit Struo authors for a run.
pub(super) const RUN_TRAILER: &str = "Struo-Loop-Run";

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    git_env(dir, &[], args)
}

/// Runs git in `dir`, the person's repository or a worktree only Struo
/// writes. Hooks, filesystem monitors, and signing never run.
fn git_env(dir: &Path, env: &[(&str, &Path)], args: &[&str]) -> Result<String> {
    let mut command = Command::new("git");
    command
        .arg("--no-pager")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_AUTHOR_NAME", "Struo")
        .env("GIT_AUTHOR_EMAIL", "loops@struo.invalid")
        .env("GIT_COMMITTER_NAME", "Struo")
        .env("GIT_COMMITTER_EMAIL", "loops@struo.invalid");
    for (name, value) in env {
        command.env(name, value);
    }
    let output = crate::commands::util::capture_command_output(&mut command)?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.iter()
                .find(|arg| !arg.starts_with('-'))
                .copied()
                .unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if output.stdout_truncated {
        bail!("git {} printed more than Struo reads", args.join(" "));
    }
    String::from_utf8(output.stdout).context("git printed non-UTF-8 output")
}

fn git_ok(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args).ok().map(|output| output.trim().to_string())
}

/// The first 12 characters of a revision, for messages.
pub(super) fn short(revision: &str) -> &str {
    revision.get(..12).unwrap_or(revision)
}

pub(super) fn head(dir: &Path) -> Result<String> {
    Ok(git(dir, &["rev-parse", "HEAD"])?.trim().to_string())
}

pub(super) fn current_branch(dir: &Path) -> Option<String> {
    git_ok(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

/// The remote's default branch, or `main`.
pub(super) fn default_branch(dir: &Path) -> String {
    git_ok(
        dir,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .and_then(|name| name.strip_prefix("origin/").map(str::to_string))
    .unwrap_or_else(|| "main".to_string())
}

/// The commit `base_branch` names, preferring the remote's copy.
pub(super) fn resolve_branch(dir: &Path, branch: &str) -> Result<String> {
    for candidate in [format!("origin/{branch}"), branch.to_string()] {
        if let Some(sha) = git_ok(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{candidate}^{{commit}}"),
            ],
        ) {
            return Ok(sha);
        }
    }
    bail!("branch `{branch}` does not exist here or on `origin`; set the loop's `base_branch` to a branch that does")
}

pub(super) fn merge_base(dir: &Path, left: &str, right: &str) -> Result<String> {
    Ok(git(dir, &["merge-base", left, right])?.trim().to_string())
}

pub(super) fn tree(dir: &Path, commit: &str) -> Result<String> {
    Ok(git(dir, &["rev-parse", &format!("{commit}^{{tree}}")])?
        .trim()
        .to_string())
}

/// Paths that differ between two commits.
pub(super) fn changed_paths(dir: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    Ok(git(
        dir,
        &["diff", "--name-only", "--no-renames", "-z", from, to],
    )?
    .split('\0')
    .filter(|path| !path.is_empty())
    .map(str::to_string)
    .collect())
}

/// The textual diff between two commits, bounded.
pub(super) fn diff(dir: &Path, from: &str, to: &str, limit: usize) -> Result<String> {
    let mut diff = git(dir, &["diff", "--no-renames", from, to])?;
    if diff.len() > limit {
        let mut end = limit;
        while !diff.is_char_boundary(end) {
            end -= 1;
        }
        diff.truncate(end);
        diff.push_str("\n[diff truncated]\n");
    }
    Ok(diff)
}

/// Whether a commit in `base..head` was authored by Struo for a run.
pub(super) fn holds_run_commits(dir: &Path, base: &str, head: &str) -> Result<bool> {
    let found = git(
        dir,
        &[
            "log",
            "--format=%H",
            &format!("--grep=^{RUN_TRAILER}:"),
            &format!("{base}..{head}"),
        ],
    )?;
    Ok(!found.trim().is_empty())
}

/// Writes the files of `commit` into a fresh `dir`, with no `.git`, so
/// nothing a step writes there can point Struo's own git commands at
/// another repository.
pub(super) fn export_tree(repo: &Path, dir: &Path, commit: &str) -> Result<()> {
    // A leftover file would survive into the fresh copy, so a directory that
    // cannot be removed stops the step.
    match std::fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error)
                .with_context(|| format!("removing the old copy at {}", dir.display()));
        }
        _ => {}
    }
    std::fs::create_dir_all(dir)?;
    let index = tempfile::tempdir()?;
    let index = index.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_path())];
    git_env(repo, &env, &["read-tree", commit])?;
    let target = dir.to_str().context("step directory path is not UTF-8")?;
    git_env(
        repo,
        &env,
        &["--work-tree", target, "checkout-index", "--all", "--force"],
    )?;
    Ok(())
}

/// Commits the files in `dir` on top of `parent`, as Struo, and returns
/// the new commit, or `None` when nothing changed. Git runs in the person's
/// repository with a private index, reading `dir` only as files, and no ref
/// moves. Ignore rules come from the files themselves, so they are the base
/// revision's plus the agent's edits to them.
pub(super) fn commit_tree(
    repo: &Path,
    dir: &Path,
    parent: &str,
    message: &str,
    run_id: &str,
) -> Result<Option<String>> {
    let scratch = tempfile::tempdir()?;
    let index = scratch.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_path())];
    let target = dir.to_str().context("step directory path is not UTF-8")?;
    git_env(repo, &env, &["read-tree", parent])?;
    git_env(
        repo,
        &env,
        &["--work-tree", target, "add", "--all", "--", "."],
    )?;
    let new_tree = git_env(repo, &env, &["write-tree"])?.trim().to_string();
    if new_tree == tree(repo, parent)? {
        return Ok(None);
    }
    // The message goes through a file: captured commands get no stdin.
    let message_file = scratch.path().join("message");
    std::fs::write(
        &message_file,
        format!("{message}\n\n{RUN_TRAILER}: {run_id}\n"),
    )?;
    let message_path = message_file
        .to_str()
        .context("temporary path is not UTF-8")?;
    let commit = git(
        repo,
        &["commit-tree", &new_tree, "-p", parent, "-F", message_path],
    )?;
    Ok(Some(commit.trim().to_string()))
}

/// Refuses a commit whose new symbolic links leave the tree or whose new
/// entries are nested repositories.
pub(super) fn check_commit_tree(repo: &Path, parent: &str, commit: &str) -> Result<()> {
    let entries = git(
        repo,
        &["diff-tree", "-r", "--no-renames", "-z", parent, commit],
    )?;
    let mut fields = entries.split('\0').filter(|field| !field.is_empty());
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let parts = meta.trim_start_matches(':').split(' ').collect::<Vec<_>>();
        let (Some(new_mode), Some(new_id)) = (parts.get(1), parts.get(3)) else {
            continue;
        };
        match *new_mode {
            "160000" => {
                bail!("the step added `{path}`, a nested repository; agents may not add submodules")
            }
            "120000" => {
                let target = git(repo, &["cat-file", "blob", new_id])?;
                if escapes(path, &target) {
                    bail!("the step added the symbolic link `{path}`, which points outside the repository");
                }
                // Each link is checked on its own text, so a link may not
                // lead through another, which could climb further.
                for prefix in walked_prefixes(path, &target) {
                    let entry = git(repo, &["ls-tree", commit, "--", &prefix])?;
                    if entry.starts_with("120000 ") {
                        bail!("the step added the symbolic link `{path}`, which leads through the link `{prefix}`; point it at the file itself");
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The directories a link's target walks through, from the repository
/// root, in order. Call only for targets `escapes` accepted.
fn walked_prefixes(link: &str, target: &str) -> Vec<String> {
    let mut parts = link.split('/').collect::<Vec<_>>();
    parts.pop();
    let mut walked = Vec::new();
    let components = target
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>();
    for (index, part) in components.iter().enumerate() {
        if *part == ".." {
            parts.pop();
            continue;
        }
        parts.push(part);
        // The last component is the link's own target; only the
        // directories on the way there must be real ones.
        if index + 1 < components.len() {
            walked.push(parts.join("/"));
        }
    }
    walked
}

fn escapes(link: &str, target: &str) -> bool {
    if target.starts_with('/') {
        return true;
    }
    let mut depth = i64::try_from(link.matches('/').count()).unwrap_or(i64::MAX);
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => depth -= 1,
            _ => depth += 1,
        }
        if depth < 0 {
            return true;
        }
    }
    false
}

/// Pushes `commit` to `branch` on `origin`. A branch only loop runs write
/// is replaced only when it still holds what a run last pushed there from
/// this repository, so a commit someone else pushed is never lost and a
/// run that replaces a fenced one can still push; the person's own branch
/// only moves forward.
pub(super) fn push(repo: &Path, commit: &str, branch: &str, owned: bool) -> Result<()> {
    let refspec = format!("{commit}:refs/heads/{branch}");
    let pushed_ref = format!("refs/struo/pushed/heads/{branch}");
    if owned {
        let expected =
            git_ok(repo, &["rev-parse", "--verify", "--quiet", &pushed_ref]).unwrap_or_default();
        let lease = format!("--force-with-lease=refs/heads/{branch}:{expected}");
        git(repo, &["push", "--quiet", &lease, "origin", &refspec]).with_context(|| {
            format!("`{branch}` on origin changed since the run last pushed it; look at what was pushed there, then delete the branch or start a new run")
        })?;
    } else {
        git(repo, &["push", "--quiet", "origin", &refspec]).with_context(|| {
            format!(
                "`{branch}` on origin has commits the run does not; pull them and continue the run"
            )
        })?;
    }
    git(repo, &["update-ref", &pushed_ref, commit])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{commit_tree, escapes, export_tree, git, head, walked_prefixes};

    #[test]
    fn a_git_file_the_agent_writes_cannot_redirect_struos_commit() {
        let repo = tempfile::tempdir().unwrap();
        let repo = repo.path();
        git(repo, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "-A"]).unwrap();
        git(repo, &["commit", "-q", "-m", "init"]).unwrap();
        let start = head(repo).unwrap();

        let step = tempfile::tempdir().unwrap();
        let dir = step.path().join("work");
        export_tree(repo, &dir, &start).unwrap();
        assert!(!dir.join(".git").exists());
        // The agent points `.git` at the person's repository and edits a file.
        std::fs::write(
            dir.join(".git"),
            format!("gitdir: {}\n", repo.join(".git").display()),
        )
        .unwrap();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();

        let commit = commit_tree(repo, &dir, &start, "loop: write", "run-1")
            .unwrap()
            .unwrap();
        assert_eq!(head(repo).unwrap(), start, "the person's branch moved");
        assert_eq!(
            git(repo, &["rev-parse", &format!("{commit}^")])
                .unwrap()
                .trim(),
            start
        );
        assert_eq!(
            git(repo, &["show", &format!("{commit}:a.txt")]).unwrap(),
            "two\n"
        );
        let files = git(repo, &["ls-tree", "-r", "--name-only", &commit]).unwrap();
        assert_eq!(files.trim(), "a.txt");
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "one\n"
        );
        assert!(git(repo, &["status", "--porcelain"])
            .unwrap()
            .trim()
            .is_empty());
    }

    #[test]
    fn a_link_walks_the_directories_on_the_way_to_its_target() {
        assert_eq!(walked_prefixes("q", "sub/p/../x"), ["sub", "sub/p"]);
        assert_eq!(walked_prefixes("src/a", "../lib/b"), ["lib"]);
        assert!(walked_prefixes("a", "b").is_empty());
    }

    #[test]
    fn links_that_climb_above_the_root_escape() {
        assert!(!escapes("src/a", "b"));
        assert!(!escapes("src/a", "../lib/b"));
        assert!(escapes("src/a", "../../b"));
        assert!(escapes("a", "/etc/passwd"));
    }
}
