//! `struo evidence record`, `export`, and `import`.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use struo_core::evidence_findings::{
    exclusions_are_normalized, sort_findings, ConcludedBy, Finding, FindingsFilter, FindingsRecord,
    FindingsStatus, ImportOutcome, RecordedBy, Repository, FINDINGS_SCHEMA, FINDINGS_TYPE,
    MAX_FINDINGS_RECORD_BYTES,
};
use struo_core::EvidenceStore;
use tokio::io::AsyncWriteExt;

use crate::cli::Output;
use crate::commands::query::write_body;

pub struct RecordRequest {
    pub findings: PathBuf,
    pub concluded_by: String,
    pub model: Option<String>,
    pub served_model: Option<String>,
    pub subject: Option<String>,
    pub revision: String,
    pub whole_tree: bool,
}

/// Findings arrive as an array, or as an object with a `findings` array such
/// as `struo.lint_results.v1`.
#[derive(Deserialize)]
#[serde(untagged)]
enum FindingsInput {
    List(Vec<Finding>),
    Report { findings: Vec<Finding> },
}

pub async fn record(workspace: &Path, output: Output, request: RecordRequest) -> Result<()> {
    let findings = read_findings(&request.findings)?;
    let mut concluded_by = ConcludedBy::parse(&request.concluded_by)?;
    concluded_by.model = request.model;
    concluded_by.served_model = request.served_model;
    let repository = Repository::open(workspace)?;
    let commit = repository
        .resolve_commit(&request.revision)?
        .with_context(|| {
            format!(
                "revision `{}` does not name a commit in this repository",
                request.revision
            )
        })?;
    let mut note = None;
    let excluded = match (&request.subject, request.whole_tree) {
        (Some(subject), false) => derived_exclusions(workspace, &repository, &commit, subject)?,
        _ => Vec::new(),
    };
    let about = repository.about(&commit, excluded)?;
    let subject = request.subject.clone();
    let prefix = repository.workspace_prefix().to_string();
    let record = match FindingsRecord::new(
        subject.clone(),
        findings.clone(),
        concluded_by.clone(),
        about.clone(),
        commit.clone(),
        prefix.clone(),
    ) {
        Ok(record) => record,
        // Many exclusions can push a record past the size cap; the whole
        // tree is a smaller, stricter scope.
        Err(_) if !about.excluded.is_empty() => {
            note = Some(
                "the exclusions made the record too large, so it covers the whole workspace"
                    .to_string(),
            );
            let about = repository.about(&commit, Vec::new())?;
            FindingsRecord::new(subject, findings, concluded_by, about, commit, prefix)?
        }
        Err(error) => return Err(error),
    };
    let store = EvidenceStore::open_workspace(workspace);
    store.append_findings(&record).await?;
    let recorded = Recorded {
        record: &record,
        note,
    };
    write_body(
        output,
        || {
            let mut human = format!(
                "recorded {} ({}) by {} about {} at {}, excluding {} {}\n",
                super::freshness::count(record.findings.len(), "finding", "findings"),
                record.status.as_str(),
                record.concluded_by.group_key(),
                record.subject.as_deref().unwrap_or("the whole workspace"),
                &record.revision[..12.min(record.revision.len())],
                record.about.excluded.len(),
                if record.about.excluded.len() == 1 {
                    "directory"
                } else {
                    "directories"
                },
            );
            if let Some(note) = &recorded.note {
                human.push_str("note: ");
                human.push_str(note);
                human.push('\n');
            }
            human
        },
        &recorded,
    )
    .await
}

#[derive(Serialize)]
struct Recorded<'a> {
    #[serde(flatten)]
    record: &'a FindingsRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

/// Exclusions for a review of `subject`, derived from the graph as loaded
/// from a clean checkout of `commit`.
fn derived_exclusions(
    workspace: &Path,
    repository: &Repository,
    commit: &str,
    subject: &str,
) -> Result<Vec<struo_core::evidence_findings::Exclusion>> {
    let head = repository.head()?;
    ensure!(
        head == commit,
        "recording a review of `{subject}` loads the build graph, so the revision must be the checked-out HEAD; check out `{commit}` first, or pass `--whole-tree` to record it against the whole workspace"
    );
    clean_head_exclusions(workspace, repository, subject)
}

/// Derives the exclusions for `subject` at a clean `HEAD`, refusing a
/// working tree that differs from it or a `HEAD` that moves while the graph
/// loads.
pub(crate) fn clean_head_exclusions(
    workspace: &Path,
    repository: &Repository,
    subject: &str,
) -> Result<Vec<struo_core::evidence_findings::Exclusion>> {
    let head = repository.head()?;
    if let Some(reason) = repository.dirty_reason()? {
        bail!(
            "{reason}; a review's scope comes from the build graph, which reads the working tree. Commit or stash the changes, or pass `--whole-tree`"
        );
    }
    let (graph_workspace, graph) =
        crate::native_invocation::query_graph(workspace).context("loading graph")?;
    let tracked = repository.tracked_files()?;
    let exclusions = crate::commands::query::test_plan::review_exclusions(
        graph_workspace.as_path(),
        &graph,
        subject,
        &tracked,
        |path| repository.is_directory(&head, path),
    )?;
    ensure!(
        repository.head()? == head,
        "HEAD moved while the build graph loaded; record the review again"
    );
    Ok(exclusions)
}

fn read_findings(path: &Path) -> Result<Vec<Finding>> {
    let mut source = String::new();
    if path == Path::new("-") {
        std::io::stdin()
            .take(MAX_FINDINGS_RECORD_BYTES as u64 + 1)
            .read_to_string(&mut source)
            .context("reading findings from standard input")?;
    } else {
        std::fs::File::open(path)
            .with_context(|| format!("opening `{}`", path.display()))?
            .take(MAX_FINDINGS_RECORD_BYTES as u64 + 1)
            .read_to_string(&mut source)
            .with_context(|| format!("reading `{}`", path.display()))?;
    }
    ensure!(
        source.len() <= MAX_FINDINGS_RECORD_BYTES,
        "findings are larger than the {MAX_FINDINGS_RECORD_BYTES} byte limit"
    );
    let input: FindingsInput = serde_json::from_str(&source).context(
        "findings must be a JSON array of findings, or an object with a `findings` array such as `struo.lint_results.v1`; each finding needs `severity` (error, warning, or note) and `message`",
    )?;
    Ok(match input {
        FindingsInput::List(findings) | FindingsInput::Report { findings } => findings,
    })
}

/// Streams findings records created after `since` as JSON lines.
pub async fn export(workspace: &Path, since: &str) -> Result<()> {
    let created_after_unix_ms = parse_time(since)?;
    let store = EvidenceStore::open_workspace(workspace);
    let mut records = store
        .load_findings(&FindingsFilter {
            created_after_unix_ms: Some(created_after_unix_ms),
            ..FindingsFilter::default()
        })
        .await?;
    records.reverse();
    let mut out = tokio::io::stdout();
    for record in records {
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        out.write_all(&line).await?;
    }
    out.flush().await?;
    Ok(())
}

fn parse_time(raw: &str) -> Result<i64> {
    if let Ok(millis) = raw.parse::<i64>() {
        return Ok(millis);
    }
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|time| time.timestamp_millis())
        .with_context(|| {
            format!("`{raw}` is not a time; use RFC 3339, such as `2026-12-20T09:00:00Z`, or Unix milliseconds")
        })
}

#[derive(Serialize)]
struct ImportReport {
    #[serde(flatten)]
    outcome: ImportOutcome,
    imported_from: String,
}

/// Reads exported records, checks everything this repository can check, and
/// stores them as `caller` records labeled with `from`.
pub async fn import(workspace: &Path, output: Output, file: &Path, from: String) -> Result<()> {
    let repository = Repository::open(workspace)?;
    let reader: Box<dyn Read> = if file == Path::new("-") {
        Box::new(std::io::stdin())
    } else {
        Box::new(
            std::fs::File::open(file).with_context(|| format!("opening `{}`", file.display()))?,
        )
    };
    // A line may hold a full record plus its JSON envelope.
    let line_cap = MAX_FINDINGS_RECORD_BYTES as u64 * 2;
    let mut reader = BufReader::new(reader);
    let mut records = Vec::new();
    let mut line_number = 0;
    loop {
        line_number += 1;
        let mut line = Vec::new();
        let read = (&mut reader)
            .take(line_cap + 1)
            .read_until(b'\n', &mut line)
            .context("reading exported evidence")?;
        if read == 0 {
            break;
        }
        ensure!(
            line.len() as u64 <= line_cap,
            "line {line_number} is longer than {line_cap} bytes"
        );
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let record: FindingsRecord = serde_json::from_slice(&line)
            .with_context(|| format!("line {line_number} is not a findings record"))?;
        let record = checked_import(&repository, record, &from)
            .with_context(|| format!("line {line_number}"))?;
        records.push(record);
    }
    let store = EvidenceStore::open_workspace(workspace);
    let outcome = store.import_findings(&records).await?;
    let report = ImportReport {
        outcome,
        imported_from: from,
    };
    write_body(
        output,
        || {
            format!(
                "imported {} findings records from {} ({} already present)\n",
                report.outcome.imported, report.imported_from, report.outcome.already_present
            )
        },
        &report,
    )
    .await
}

fn checked_import(
    repository: &Repository,
    mut record: FindingsRecord,
    from: &str,
) -> Result<FindingsRecord> {
    ensure!(
        record.schema == FINDINGS_SCHEMA && record.record_type == FINDINGS_TYPE,
        "record `{}` has schema `{}` and type `{}`, not `{FINDINGS_SCHEMA}` findings",
        record.id,
        record.schema,
        record.record_type
    );
    ensure!(
        record.workspace_prefix == repository.workspace_prefix(),
        "record `{}` was made in workspace `{}` of its repository, not `{}`",
        record.id,
        record.workspace_prefix,
        repository.workspace_prefix()
    );
    ensure!(
        record.about.root.format == repository.object_format(),
        "record `{}` uses {} object ids, but this repository uses {}",
        record.id,
        record.about.root.format,
        repository.object_format()
    );
    ensure!(
        exclusions_are_normalized(&record.about.excluded),
        "record `{}` lists excluded directories that are not normalized",
        record.id
    );
    ensure!(
        record.subject.is_some() || record.about.excluded.is_empty(),
        "record `{}` reviews the whole workspace but excludes directories",
        record.id
    );
    let mut findings = record.findings.clone();
    sort_findings(&mut findings)?;
    ensure!(
        findings == record.findings && record.status == FindingsStatus::of(&record.findings),
        "record `{}` has findings or a status Struo would not have written",
        record.id
    );
    ensure!(
        record.compute_content_digest()? == record.content_digest,
        "record `{}` does not match its content digest",
        record.id
    );
    if let Some(commit) = repository.resolve_commit(&record.revision)? {
        for exclusion in &record.about.excluded {
            ensure!(
                repository.is_directory(&commit, &exclusion.path)?,
                "record `{}` excludes `{}`, which is not a directory at its revision",
                record.id,
                exclusion.path
            );
        }
        let recomputed = repository.about(&commit, record.about.excluded.clone())?;
        ensure!(
            recomputed == record.about,
            "record `{}` claims coverage that does not match its revision",
            record.id
        );
    }
    record.check_size()?;
    record.recorded_by = RecordedBy::Caller;
    record.imported_from = Some(from.to_string());
    Ok(record)
}
