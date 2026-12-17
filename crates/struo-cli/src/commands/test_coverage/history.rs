use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use struo_core::WorkspacePath;

use crate::commands::test_schedule::hosted::client::{deflate_bytes, Host};

/// Whether the server holds the checked-out commit's files after a sync,
/// which decides how coverage selection asks for its decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Files {
    /// The server has them and can diff them itself.
    Stored,
    /// The server has them, but a job is still writing them.
    Pending,
    /// They couldn't be uploaded.
    Unavailable,
    /// The server has no files endpoints: it was sent the listing, and
    /// selection diffs on the client.
    Legacy,
}

impl Files {
    /// What a run that asks the server to diff records when it can't, as
    /// `tuist mix test` sends it.
    pub fn fallback_reason(self) -> Option<&'static str> {
        match self {
            Self::Pending => Some("commit_files_pending"),
            Self::Unavailable => Some("commit_files_unavailable"),
            Self::Stored | Self::Legacy => None,
        }
    }
}

/// How many bases the server offers are compared: each is one
/// `git diff --name-only` over two trees.
const UPLOAD_BASES: usize = 4;

struct History {
    repository: String,
    format: String,
    /// Within the server's window, nearest first, as `git log` lists them.
    commits: Vec<Value>,
    deepen_budget: Duration,
    batch: usize,
    file_limit: usize,
}

/// Uploads the commit graph within the server's window and, for coverage,
/// the files of `commit`: one `git-history/missing` asks which commits and
/// whether the commit's files the server lacks, the files go to the URL it
/// signs as Git's raw diff from the nearest base the checkout has (or the
/// whole tree), and `git-history` stores the commits, the branch head and
/// the files together, as `tuist_ex` and the Tuist CLI do. A server without
/// the combined endpoints gets the commits and the listing as before.
pub(super) async fn sync(workspace: &Path, host: &Host, commit: &str) -> Result<Files> {
    let history = collect(workspace, host, commit).await?;
    let shas = history
        .commits
        .iter()
        .map(|entry| &entry["sha"])
        .collect::<Vec<_>>();
    let parents = history
        .commits
        .iter()
        .find(|entry| entry["sha"] == commit)
        .map_or(json!([]), |entry| entry["parents"].clone());
    let request = json!({"repository_url": history.repository, "shas": shas,
        "files_sha": commit, "parent_shas": parents});
    let Some(missing) = host
        .post_optional("git-history/missing", &request, true)
        .await?
    else {
        sync_legacy(workspace, host, &history, commit).await?;
        return Ok(Files::Legacy);
    };
    let missing_commits = missing["missing_commits"]
        .as_array()
        .context("missing Git history response")?;
    let pending = missing["pending_files"]
        .as_array()
        .is_some_and(|pending| pending.contains(&json!(commit)));
    let missing_files = missing["missing_files"]
        .as_array()
        .context("missing Git history files response")?;
    let (files, mut status) = match missing_files.first() {
        _ if pending => (None, Files::Pending),
        None => (None, Files::Stored),
        Some(offer) => match prepare_files(workspace, host, &history, commit, offer).await {
            Ok(files) => (Some(files), Files::Stored),
            Err(error) => {
                tracing::warn!(%error, "the commit's files could not be uploaded");
                (None, Files::Unavailable)
            }
        },
    };
    let mut body = json!({"repository_url": history.repository, "object_format": history.format,
        "commits": parents_first(&history.commits, missing_commits),
        "branch_heads": branch_heads(workspace, commit).await});
    if let Some(files) = &files {
        body["files"] = files.clone();
    }
    let response = host
        .post_optional("git-history", &body, true)
        .await?
        .context("the server lacks the Git history upload it offered")?;
    if let Some(files) = files {
        status = match response["files_status"].as_str() {
            Some("written") => Files::Stored,
            Some("queued") => Files::Pending,
            // The base's files expired meanwhile: the tree instead.
            Some("rejected") if files.get("base_sha").is_some() => {
                upload_tree(workspace, host, &history, commit)
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!(%error, "the commit's tree could not be uploaded");
                        Files::Unavailable
                    })
            }
            other => {
                tracing::warn!(status = ?other, reason = ?response["files_reason"],
                    "the server didn't store the commit's files");
                Files::Unavailable
            }
        };
    }
    Ok(status)
}

async fn collect(workspace: &Path, host: &Host, commit: &str) -> Result<History> {
    ensure!(
        git(workspace, &["rev-parse", "--show-prefix"])
            .await?
            .is_empty(),
        "coverage history requires the repository root"
    );
    let repository = git(workspace, &["remote", "get-url", "origin"]).await?;
    let settings = host.get("git-history/settings").await?;
    let window = setting(&settings, "window_commits", 10_000)?;
    let days = setting(&settings, "window_days", 3650)?;
    let budget = setting(&settings, "deepen_budget_seconds", 600).unwrap_or(60);
    let batch = setting(&settings, "upload_batch_size", 10_000)?;
    let file_limit = setting(&settings, "commit_file_limit", 1_000_000)?;
    let format = git(workspace, &["rev-parse", "--show-object-format"]).await?;
    let shallow = git(workspace, &["rev-parse", "--is-shallow-repository"]).await? == "true";
    let since = chrono::Utc::now() - chrono::Duration::days(i64::try_from(days)?);
    let log = git(
        workspace,
        &[
            "log",
            &format!("-n{window}"),
            &format!("--since={}", since.to_rfc3339()),
            "--topo-order",
            "--format=%H%x00%P%x00%cI",
            commit,
        ],
    )
    .await?;
    let mut commits = Vec::new();
    for line in log.lines() {
        let fields = line.split('\0').collect::<Vec<_>>();
        ensure!(fields.len() == 3, "invalid Git history record");
        let mut parents = fields[1]
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        // A shallow clone's boundary commits show no parents; their objects
        // still name them.
        if shallow && parents.is_empty() {
            let object = git(workspace, &["cat-file", "-p", fields[0]]).await?;
            parents = object
                .lines()
                .take_while(|line| !line.is_empty())
                .filter_map(|line| line.strip_prefix("parent ").map(str::to_owned))
                .collect();
        }
        commits.push(json!({"sha": fields[0], "parents": parents, "committed_at": fields[2]}));
    }
    Ok(History {
        repository,
        format,
        commits,
        deepen_budget: Duration::from_secs(u64::try_from(budget)?),
        batch,
        file_limit,
    })
}

/// The commits the server lacks, parents before children.
fn parents_first(commits: &[Value], missing: &[Value]) -> Vec<Value> {
    commits
        .iter()
        .rev()
        .filter(|entry| missing.contains(&entry["sha"]))
        .cloned()
        .collect()
}

/// The checked-out branch at `commit`, which places the run's commits on
/// the server's branches.
async fn branch_heads(workspace: &Path, commit: &str) -> Vec<Value> {
    let branch = struo_events_client::environment::ci_branch().or(git(
        workspace,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
    )
    .await
    .ok());
    branch
        .filter(|branch| !branch.is_empty())
        .map_or_else(Vec::new, |branch| {
            vec![json!({"branch": branch, "sha": commit,
                "observed_at": chrono::Utc::now().to_rfc3339()})]
        })
}

/// Uploads the commit's files to the URL `offer` signed and returns the
/// `files` that name the upload.
async fn prepare_files(
    workspace: &Path,
    host: &Host,
    history: &History,
    commit: &str,
    offer: &Value,
) -> Result<Value> {
    let bases = offer["bases"].as_array().map_or_else(Vec::new, |bases| {
        bases.iter().filter_map(Value::as_str).collect::<Vec<_>>()
    });
    let key = offer["storage_key"]
        .as_str()
        .context("missing files storage key")?;
    let url = offer["upload_url"]
        .as_str()
        .context("missing files upload URL")?;
    let (base, output) = files_upload(workspace, commit, &bases, history.deepen_budget).await?;
    host.put_storage(url, deflate_bytes(&output)?).await?;
    let mut files = json!({"sha": commit, "storage_key": key});
    if let Some(base) = base {
        files["base_sha"] = base.into();
    }
    Ok(files)
}

/// The commit's whole tree through `git-history/files`, after the server
/// rejected a diff.
async fn upload_tree(
    workspace: &Path,
    host: &Host,
    history: &History,
    commit: &str,
) -> Result<Files> {
    let missing = host
        .post(
            "git-history/files/missing",
            &json!({"repository_url": history.repository, "shas": [commit]}),
        )
        .await?;
    let Some(offer) = missing["missing"]
        .as_array()
        .and_then(|offers| offers.first())
    else {
        let pending = missing["pending"]
            .as_array()
            .is_some_and(|pending| pending.contains(&json!(commit)));
        return Ok(if pending {
            Files::Pending
        } else {
            Files::Stored
        });
    };
    let key = offer["storage_key"]
        .as_str()
        .context("missing files storage key")?;
    let (_, output) = files_upload(workspace, commit, &[], history.deepen_budget).await?;
    host.put_storage(
        offer["upload_url"]
            .as_str()
            .context("missing files upload URL")?,
        deflate_bytes(&output)?,
    )
    .await?;
    let stored = host
        .post(
            "git-history/files",
            &json!({"repository_url": history.repository, "sha": commit, "storage_key": key}),
        )
        .await?;
    Ok(match stored["status"].as_str() {
        Some("written") => Files::Stored,
        Some("queued") => Files::Pending,
        _ => Files::Unavailable,
    })
}

/// What uploads `commit`'s files: Git's raw diff from the base among
/// `bases` (the server's, nearest first) that changes the fewest files, or,
/// when the checkout has none of them, no base and the whole tree. A shallow
/// clone without any base fetches the nearest one's trees first, within the
/// deepen budget. Only trees are read, never blobs.
async fn files_upload(
    workspace: &Path,
    commit: &str,
    bases: &[&str],
    budget: Duration,
) -> Result<(Option<String>, Vec<u8>)> {
    let mut local = Vec::new();
    for base in bases {
        if git(
            workspace,
            &["cat-file", "-e", &format!("{base}^{{commit}}")],
        )
        .await
        .is_ok()
        {
            local.push(*base);
        }
    }
    if local.is_empty() {
        if let Some(base) = bases.first() {
            if git(workspace, &["rev-parse", "--is-shallow-repository"]).await? == "true"
                && git_bytes(
                    workspace,
                    &[
                        "fetch",
                        "--quiet",
                        "--no-tags",
                        "--refmap=",
                        "--depth=1",
                        "--filter=blob:none",
                        "origin",
                        base,
                    ],
                    budget,
                )
                .await
                .is_ok()
            {
                local.push(*base);
            }
        }
    }
    let mut nearest: Option<(&str, usize)> = None;
    for base in local.into_iter().take(UPLOAD_BASES) {
        let Ok(names) = git_bytes(
            workspace,
            &["diff", "--name-only", "-z", "--no-renames", base, commit],
            Duration::from_secs(30),
        )
        .await
        else {
            continue;
        };
        let size = names.split(|byte| *byte == 0).count().saturating_sub(1);
        if nearest.is_none_or(|(_, smallest)| size < smallest) {
            nearest = Some((base, size));
        }
    }
    Ok(match nearest {
        Some((base, _)) => (
            Some(base.to_owned()),
            git_bytes(
                workspace,
                &[
                    "diff",
                    "--raw",
                    "-z",
                    "--no-renames",
                    "--no-abbrev",
                    base,
                    commit,
                ],
                Duration::from_secs(30),
            )
            .await?,
        ),
        None => (
            None,
            git_bytes(
                workspace,
                &["ls-tree", "-r", "-z", "--full-tree", commit],
                Duration::from_secs(30),
            )
            .await?,
        ),
    })
}

/// The commits and the listing, for a server without the combined
/// endpoints.
async fn sync_legacy(workspace: &Path, host: &Host, history: &History, commit: &str) -> Result<()> {
    let (batch, limit) = (history.batch, history.file_limit);
    let oldest_first = history.commits.iter().rev().cloned().collect::<Vec<_>>();
    for chunk in oldest_first.chunks(batch) {
        let shas = chunk.iter().map(|entry| &entry["sha"]).collect::<Vec<_>>();
        let missing = host
            .post(
                "git-history/commits/missing",
                &json!({"repository_url": history.repository, "shas": shas}),
            )
            .await?;
        let missing = missing["missing"]
            .as_array()
            .context("missing Git history response")?;
        let records = chunk
            .iter()
            .filter(|entry| missing.contains(&entry["sha"]))
            .collect::<Vec<_>>();
        if !records.is_empty() {
            host.post(
                "git-history/commits",
                &json!({"repository_url": history.repository, "object_format": history.format, "commits": records}),
            )
            .await?;
        }
    }
    sync_listing(workspace, host, &history.repository, commit, batch, limit).await
}

async fn sync_listing(
    workspace: &Path,
    host: &Host,
    repository: &str,
    commit: &str,
    batch: usize,
    limit: usize,
) -> Result<()> {
    let missing = host
        .post(
            "git-history/listings/missing",
            &json!({"repository_url": repository, "shas": [commit]}),
        )
        .await?;
    if !missing["missing"]
        .as_array()
        .context("missing listing response")?
        .contains(&json!(commit))
    {
        return Ok(());
    }
    let tree = git(workspace, &["ls-tree", "-r", "-z", commit]).await?;
    let mut files = Vec::new();
    for entry in tree.split('\0').filter(|entry| !entry.is_empty()) {
        let (header, path) = entry.split_once('\t').context("invalid Git tree entry")?;
        WorkspacePath::try_from(path)?;
        let fields = header.split_whitespace().collect::<Vec<_>>();
        ensure!(fields.len() == 3, "invalid Git tree header");
        files.push(json!({"path": path, "git_blob_id": fields[2], "mode": u32::from_str_radix(fields[0], 8)?}));
        ensure!(
            files.len() <= limit,
            "Git listing exceeds server limit; retaining graph selection"
        );
    }
    for (index, chunk) in files.chunks(batch.min(20_000)).enumerate() {
        let complete = (index + 1) * batch.min(20_000) >= files.len();
        host.post("git-history/listings", &json!({"repository_url": repository, "sha": commit, "files": chunk, "complete": complete, "truncated": false, "files_count": files.len()})).await?;
    }
    Ok(())
}

fn setting(value: &Value, field: &str, maximum: usize) -> Result<usize> {
    let number = value[field]
        .as_u64()
        .context("invalid Git history settings")?;
    let number = usize::try_from(number)?;
    ensure!(number > 0, "invalid Git history limit");
    Ok(number.min(maximum))
}

async fn git(workspace: &Path, args: &[&str]) -> Result<String> {
    let output = git_bytes(workspace, args, Duration::from_secs(10)).await?;
    Ok(String::from_utf8(output)?
        .trim_end_matches('\n')
        .to_string())
}

async fn git_bytes(workspace: &Path, args: &[&str], timeout: Duration) -> Result<Vec<u8>> {
    let mut command = tokio::process::Command::new("git");
    command
        .current_dir(workspace)
        .arg("--no-replace-objects")
        .args(args)
        .kill_on_drop(true);
    let output =
        crate::commands::util::capture_tokio_command_output(&mut command, Some(timeout)).await?;
    ensure!(
        output.status.success() && !output.stdout_truncated,
        "Git history unavailable or exceeds output limit"
    );
    Ok(output.stdout)
}
