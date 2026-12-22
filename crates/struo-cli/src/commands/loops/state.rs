//! A run's durable record: where it is, what each step concluded, and every
//! access it made, kept as one JSON file per run under `.struo/loops/`.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use fd_lock::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use struo_frontend::loops::{RecordedCall, Step};

pub(super) const RUN_SCHEMA: &str = "struo.loop_run.v1";
/// Access records kept per run. Older ones are dropped first and counted.
const MAX_ACCESS_RECORDS: usize = 10_000;
/// History entries kept per run.
const MAX_HISTORY: usize = 2_000;
/// The largest run record Struo writes.
const MAX_RECORD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunStatus {
    Running,
    /// Waiting for a person or a module condition; `struo run` continues.
    Waiting,
    /// An infrastructure problem a person must look at.
    NeedsAttention,
    Passed,
    Failed,
    NothingToChange,
    /// A newer definition revision replaced this run.
    Fenced,
}

impl RunStatus {
    pub(crate) fn is_final(self) -> bool {
        matches!(
            self,
            Self::Passed | Self::Failed | Self::NothingToChange | Self::Fenced
        )
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::NeedsAttention => "needs_attention",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NothingToChange => "nothing_to_change",
            Self::Fenced => "fenced",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepStatus {
    Passed,
    Failed,
    Skipped,
    /// The step could not produce a result, for reasons that are not the
    /// code's fault, such as a sandbox or network refusal.
    Errored,
    Changed,
    Unchanged,
    Answered,
    Done,
}

/// What one step concluded at one commit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StepResult {
    pub(crate) step: String,
    pub(crate) kind: String,
    pub(crate) attempt: u32,
    pub(crate) status: StepStatus,
    /// The commit the result is about.
    pub(crate) revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<Value>,
    /// Why it failed, bounded, for the step a send-back returns to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) detail: Option<String>,
    /// Evidence records the step wrote, such as review findings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) evidence: Vec<String>,
    /// For agent steps, the fingerprint the result is reused under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fingerprint: Option<String>,
    /// Actions served from a cache, and all actions, for verb steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cache: Option<CacheCounts>,
    pub(crate) at_unix_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct CacheCounts {
    pub(crate) hits: u64,
    pub(crate) total: u64,
}

/// One access a run made: a secret read or a request through a step proxy.
/// It never holds a value, a body, or a query string.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AccessRecord {
    pub(crate) kind: String,
    pub(crate) record: Value,
}

/// A send-back's reasons, handed to the step the run returns to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Reason {
    pub(crate) step: String,
    pub(crate) condition: String,
    pub(crate) detail: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct HistoryEntry {
    pub(crate) at_unix_ms: u64,
    pub(crate) event: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub(crate) detail: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Approval {
    pub(crate) by: String,
    pub(crate) provenance: String,
    pub(crate) revision: String,
    pub(crate) at_unix_ms: u64,
}

/// A person's permission for the steps a `granted` condition guards.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Grant {
    /// The digest of the request it was given for.
    pub(crate) digest: String,
    pub(crate) by: String,
    /// `local` for a grant given at this machine's terminal, `server` for
    /// one a server reported.
    pub(crate) provenance: String,
    pub(crate) at_unix_ms: u64,
}

/// What a pending `granted` condition asks a person to allow.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct GrantRequest {
    pub(crate) role: String,
    pub(crate) digest: String,
    pub(crate) request: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RunRecord {
    pub(crate) schema: String,
    pub(crate) id: String,
    #[serde(rename = "loop")]
    pub(crate) loop_target: String,
    pub(crate) key: String,
    pub(crate) definition_digest: String,
    /// The commit the definition was read from.
    pub(crate) definition_revision: String,
    pub(crate) inputs: Value,
    pub(crate) base_branch: String,
    pub(crate) base: String,
    /// The branch Struo pushes candidates to.
    pub(crate) branch: String,
    /// The commit the run started on.
    pub(crate) start: String,
    pub(crate) start_is_candidate: bool,
    pub(crate) latest: String,
    pub(crate) status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    /// The index of the next step to run.
    pub(crate) position: usize,
    pub(crate) retries: u32,
    #[serde(default)]
    pub(crate) attempts: BTreeMap<String, u32>,
    /// The latest result of each step.
    #[serde(default)]
    pub(crate) results: BTreeMap<String, StepResult>,
    /// Step names in the loop's order, so reports list results as the loop reads.
    #[serde(default)]
    pub(crate) step_order: Vec<String>,
    /// Trees `edit` steps produced, so a repeat stops the run.
    #[serde(default)]
    pub(crate) produced_trees: Vec<String>,
    /// Reasons for the step the last send-back returned to.
    #[serde(default)]
    pub(crate) reasons: Vec<Reason>,
    /// Every call a loop function made, in order. The function is evaluated
    /// against them to find what runs next.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) calls: Vec<RecordedCall>,
    /// Answers by step name, and in a loop function by call, such as
    /// `confirm:2` for the second question `confirm` asks.
    #[serde(default)]
    pub(crate) answers: BTreeMap<String, Value>,
    /// For each answer the run used, a digest of what its step saw then. A
    /// change asks the person again.
    #[serde(default)]
    pub(crate) answer_seen: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) approvals: Vec<Approval>,
    /// Grants given at this machine, by grant name. A run a server started
    /// never reads them.
    #[serde(default)]
    pub(crate) grants: BTreeMap<String, Grant>,
    /// For each grant, the commit its guarded steps started from.
    #[serde(default)]
    pub(crate) guard_commits: BTreeMap<String, String>,
    /// Grants the run waits for, by name.
    #[serde(default)]
    pub(crate) grant_requests: BTreeMap<String, GrantRequest>,
    /// Whether a server started the run, so only the server's lease and
    /// grants advance it.
    #[serde(default)]
    pub(crate) server: bool,
    /// The commit an observed approval last held at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) approved_at: Option<String>,
    #[serde(default)]
    pub(crate) access: Vec<AccessRecord>,
    #[serde(default)]
    pub(crate) access_dropped: u64,
    #[serde(default)]
    pub(crate) history: Vec<HistoryEntry>,
    pub(crate) created_at_unix_ms: u64,
    pub(crate) updated_at_unix_ms: u64,
}

impl RunRecord {
    pub(crate) fn note(&mut self, event: &str, detail: Value) {
        if self.history.len() >= MAX_HISTORY {
            self.history.remove(0);
        }
        self.history.push(HistoryEntry {
            at_unix_ms: now_ms(),
            event: event.to_string(),
            detail,
        });
    }

    pub(crate) fn add_access(&mut self, records: impl IntoIterator<Item = AccessRecord>) {
        for record in records {
            if self.access.len() >= MAX_ACCESS_RECORDS {
                self.access.remove(0);
                self.access_dropped += 1;
            }
            self.access.push(record);
        }
    }

    pub(crate) fn attempt(&self, step: &str) -> u32 {
        self.attempts.get(step).copied().unwrap_or(0)
    }

    /// The question a loop function waits for a person to answer.
    pub(crate) fn question(&self) -> Option<&RecordedCall> {
        self.calls.last().filter(|call| {
            self.status == RunStatus::Waiting
                && call.outcome.is_none()
                && matches!(call.call.step(), Some(Step::AskPerson { .. }))
        })
    }

    /// Whether the latest commit is one an agent or command produced, or
    /// one the run started on that holds such commits.
    pub(crate) fn latest_is_candidate(&self) -> bool {
        self.latest != self.start || self.start_is_candidate
    }
}

/// Where one loop's runs live.
pub(crate) struct RunStore {
    root: PathBuf,
}

impl RunStore {
    pub(crate) fn new(workspace: &Path) -> Self {
        Self {
            root: workspace.join(".struo/loops"),
        }
    }

    fn run_dir(&self, loop_target: &str, key: &str) -> PathBuf {
        self.root
            .join("runs")
            .join(path_component(loop_target))
            .join(path_component(key))
    }

    pub(crate) fn record_path(&self, loop_target: &str, key: &str) -> PathBuf {
        self.run_dir(loop_target, key).join("run.json")
    }

    /// The run's private scratch space: worktrees, step directories, and its
    /// cache store. Deleted when the run finishes.
    pub(crate) fn scratch(&self, run_id: &str) -> PathBuf {
        self.root.join("scratch").join(run_id)
    }

    /// Takes the lock for one run key, so two processes never advance it
    /// together.
    pub(crate) fn lock(&self, loop_target: &str, key: &str) -> Result<RwLock<File>> {
        let dir = self.run_dir(loop_target, key);
        std::fs::create_dir_all(&dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("run.lock"))?;
        Ok(RwLock::new(file))
    }

    pub(crate) fn load(&self, loop_target: &str, key: &str) -> Result<Option<RunRecord>> {
        let path = self.record_path(loop_target, key);
        match std::fs::read(&path) {
            Ok(bytes) => {
                Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
                    format!("reading loop run `{}`", path.display())
                })?))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading `{}`", path.display())),
        }
    }

    pub(crate) fn save(&self, record: &mut RunRecord) -> Result<()> {
        record.updated_at_unix_ms = now_ms();
        let bytes = serde_json::to_vec_pretty(record)?;
        if bytes.len() > MAX_RECORD_BYTES {
            bail!(
                "loop run `{}` grew past {MAX_RECORD_BYTES} bytes",
                record.id
            );
        }
        let path = self.record_path(&record.loop_target, &record.key);
        let parent = path.parent().context("run record has no directory")?;
        std::fs::create_dir_all(parent)?;
        // A new run for the same key keeps the one it replaces, with its
        // access log, under the old run's id.
        if let Some(previous) = self.load(&record.loop_target, &record.key)? {
            if previous.id != record.id {
                let history = parent.join("history");
                std::fs::create_dir_all(&history)?;
                std::fs::rename(
                    &path,
                    history.join(format!("{}.json", path_component(&previous.id))),
                )
                .context("keeping the run this one replaces")?;
            }
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&path)
            .with_context(|| format!("writing `{}`", path.display()))?;
        Ok(())
    }

    /// Every run record, newest first, up to `limit`.
    pub(crate) fn list(&self, loop_target: Option<&str>, limit: usize) -> Result<Vec<RunRecord>> {
        let runs = self.root.join("runs");
        let mut records = Vec::new();
        let loops = match loop_target {
            Some(target) => vec![runs.join(path_component(target))],
            None => read_dirs(&runs)?,
        };
        for dir in loops {
            for key in read_dirs(&dir)? {
                if let Ok(bytes) = std::fs::read(key.join("run.json")) {
                    if let Ok(record) = serde_json::from_slice::<RunRecord>(&bytes) {
                        records.push(record);
                    }
                }
            }
        }
        records.sort_by_key(|record| std::cmp::Reverse(record.updated_at_unix_ms));
        records.truncate(limit);
        Ok(records)
    }

    /// The run with `id`, or the one run whose id starts with it, including
    /// runs a newer run for the same key replaced.
    pub(crate) fn find(&self, id: &str) -> Result<RunRecord> {
        if id.len() < 8 {
            bail!("`{id}` is too short to name a run; pass at least 8 characters of its id");
        }
        let mut matches = Vec::new();
        for dir in read_dirs(&self.root.join("runs"))? {
            for key in read_dirs(&dir)? {
                let mut files = vec![key.join("run.json")];
                if let Ok(entries) = std::fs::read_dir(key.join("history")) {
                    files.extend(entries.filter_map(Result::ok).map(|entry| entry.path()));
                }
                for file in files {
                    let Ok(bytes) = std::fs::read(&file) else {
                        continue;
                    };
                    let Ok(record) = serde_json::from_slice::<RunRecord>(&bytes) else {
                        continue;
                    };
                    if record.id == id {
                        return Ok(record);
                    }
                    if record.id.starts_with(id) {
                        matches.push(record);
                    }
                }
            }
        }
        match matches.len() {
            0 => bail!("no loop run has id `{id}`; list runs with `struo query loop-runs`"),
            1 => Ok(matches.remove(0)),
            count => bail!("{count} loop runs have ids starting with `{id}`; pass more of the id"),
        }
    }
}

fn read_dirs(dir: &Path) -> Result<Vec<PathBuf>> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Ok(entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

/// A file name for a target id or key: readable, and distinct for
/// distinct inputs.
pub(crate) fn path_component(value: &str) -> String {
    let readable = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect::<String>();
    let digest = blake3::hash(value.as_bytes()).to_hex();
    format!("{readable}-{}", &digest[..12])
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
