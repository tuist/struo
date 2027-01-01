//! Runs one step that is not a decision: an agent step, an edit, or a
//! verb step, and reports what it concluded.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::{json, Value};
use struo_core::evidence_findings::{
    ConcludedBy, ConcluderKind, Finding, FindingsRecord, RecordedBy, Repository,
};
use struo_frontend::loops::{Agent, Step, TargetRef};
use struo_frontend::TriggerInvocation;

use super::agent::{AgentOutcome, AgentRun};
use super::engine::Run;
use super::git;
use super::state::{AccessRecord, CacheCounts, Reason, StepResult, StepStatus};

const DIFF_LIMIT: usize = 256 * 1024;
const DETAIL_LIMIT: usize = 16 * 1024;

/// What a step did, and what it means for the run.
pub(super) struct Executed {
    pub(super) result: StepResult,
    pub(super) access: Vec<AccessRecord>,
    pub(super) effect: Effect,
    pub(super) approved_at: Option<String>,
}

/// What a step receives from earlier ones.
#[derive(Default)]
pub(super) struct StepInput {
    /// Results by step name.
    pub(super) sees: serde_json::Map<String, Value>,
    /// Why earlier work was sent back.
    pub(super) reasons: Vec<Reason>,
}

pub(super) enum Effect {
    None,
    NewLatest { commit: String, tree: String },
    NothingToChange,
    Fail(String),
    Attention(String),
    Wait(String),
}

impl Executed {
    pub(super) fn plain(result: StepResult, access: Vec<AccessRecord>) -> Self {
        Self {
            result,
            access,
            effect: Effect::None,
            approved_at: None,
        }
    }

    /// A step that could not produce a result for reasons outside the
    /// code, which a person must look at; it never reaches an agent.
    pub(super) fn errored(run: &Run, step: &Step, reason: &str) -> Self {
        let result = run.result(step, StepStatus::Errored, None, Some(bound(reason)));
        Self {
            result,
            access: Vec::new(),
            effect: Effect::Attention(format!("`{}` errored: {}", step.name(), bound(reason))),
            approved_at: None,
        }
    }
}

impl Run {
    /// What a step of a `steps` loop receives.
    pub(super) fn step_input(&self, step: &Step) -> StepInput {
        let sees = step
            .sees()
            .iter()
            .filter_map(|name| {
                self.record.results.get(name).map(|result| {
                    (
                        name.clone(),
                        json!({"status": result.status, "output": result.output}),
                    )
                })
            })
            .collect();
        StepInput {
            sees,
            reasons: self.record.reasons.clone(),
        }
    }

    pub(super) async fn execute(&self, step: &Step, input: &StepInput) -> Result<Executed> {
        match step {
            Step::Edit {
                agent,
                command,
                candidates,
                ..
            } => {
                if *candidates > 1 {
                    anyhow::bail!(
                        "`{}` asks for {candidates} candidates, which this version of Struo runs one at a time; set `candidates = 1`",
                        step.name()
                    );
                }
                let agent = match (agent, command) {
                    (Some(agent), _) => agent.clone(),
                    (None, Some(argv)) => command_agent(argv)?,
                    (None, None) => {
                        anyhow::bail!("`{}` has neither an agent nor a command", step.name())
                    }
                };
                self.edit(step, &agent, input).await
            }
            Step::Review { agent, target, .. } => {
                self.ask(
                    step,
                    agent,
                    input,
                    Some(self.definition_file("findings.schema.json", FINDINGS_SCHEMA)?),
                    target.as_deref(),
                )
                .await
            }
            Step::AskAgent { agent, output, .. } => {
                let schema = self.package_dir().join(output);
                self.ask(step, agent, input, Some(schema), None).await
            }
            Step::Verb {
                verb,
                targets,
                affected,
                ..
            } => self.verb(step, verb, targets, *affected).await,
            _ => anyhow::bail!("`{}` is not run by `execute`", step.name()),
        }
    }

    /// A file Struo supplies to agents, alone in its own directory: agents
    /// see the directory that holds a schema, and the rest of the run's
    /// scratch files are not theirs to read.
    fn definition_file(&self, name: &str, contents: &str) -> Result<PathBuf> {
        let dir = self.scratch.join("schemas");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(name);
        if !path.exists() {
            std::fs::write(&path, contents)?;
        }
        Ok(path)
    }

    fn step_scratch(&self, step: &Step) -> Result<PathBuf> {
        let path = self.scratch.join("steps").join(format!(
            "{}-{}",
            super::state::path_component(step.name()),
            self.record.attempt(step.name())
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// The task data an agent receives.
    fn request(&self, step: &Step, input: &StepInput, extra: Value) -> Value {
        let mut request = json!({
            "step": step.name(),
            "kind": step.kind(),
            "attempt": self.record.attempt(step.name()),
            "inputs": self.record.inputs,
            "sees": input.sees,
            "reasons": input.reasons,
        });
        if let (Some(target), Value::Object(extra)) = (request.as_object_mut(), extra) {
            target.extend(extra);
        }
        request
    }

    fn fingerprint(
        &self,
        step: &Step,
        agent: &Agent,
        request: &Value,
        schema: Option<&PathBuf>,
    ) -> Result<String> {
        let prompt = std::fs::read(self.package_dir().join(&agent.prompt)).unwrap_or_default();
        let schema = schema.map(std::fs::read).transpose()?.unwrap_or_default();
        // The attempt number changes every round; what the agent is asked
        // about is the rest of the request.
        let mut request = request.clone();
        if let Some(fields) = request.as_object_mut() {
            fields.remove("attempt");
        }
        let mut hasher = blake3::Hasher::new();
        for part in [
            git::tree(&self.workspace, &self.record.base)?.as_bytes(),
            git::tree(&self.workspace, &self.record.latest)?.as_bytes(),
            serde_json::to_string(&request)?.as_bytes(),
            &prompt,
            &schema,
            self.record.definition_digest.as_bytes(),
            serde_json::to_string(agent)?.as_bytes(),
            step.name().as_bytes(),
        ] {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        Ok(format!("blake3:{}", hasher.finalize().to_hex()))
    }

    async fn run_agent(
        &self,
        step: &Step,
        agent: &Agent,
        worktree: PathBuf,
        writable: bool,
        request: Value,
        output_schema: Option<PathBuf>,
    ) -> Result<AgentOutcome> {
        let scratch = self.step_scratch(step)?;
        let outcome = super::agent::run(AgentRun {
            agent,
            package_dir: self.package_dir(),
            worktree,
            writable,
            request,
            output_schema,
            scratch: scratch.clone(),
            attribution: self.attribution(step.name()),
            secrets: &self.secrets,
            resources: self.resources.clone(),
        })
        .await;
        let _ = std::fs::remove_dir_all(&scratch);
        outcome
    }

    /// A `review` or `ask_agent`: the agent reads the latest commit and
    /// returns data. Reused within the run when its fingerprint matches.
    async fn ask(
        &self,
        step: &Step,
        agent: &Agent,
        input: &StepInput,
        schema: Option<PathBuf>,
        target: Option<&str>,
    ) -> Result<Executed> {
        let request = self.request(
            step,
            input,
            json!({
                "target": target,
                "diff": git::diff(&self.workspace, &self.record.base, &self.record.latest, DIFF_LIMIT)?,
            }),
        );
        let fingerprint = self.fingerprint(step, agent, &request, schema.as_ref())?;
        if let Some(previous) = self.record.results.get(step.name()) {
            if previous.fingerprint.as_deref() == Some(fingerprint.as_str())
                && matches!(previous.status, StepStatus::Passed)
            {
                let mut result = previous.clone();
                result.revision.clone_from(&self.record.latest);
                return Ok(Executed::plain(result, Vec::new()));
            }
        }
        let worktree = self
            .scratch
            .join("worktrees")
            .join(super::state::path_component(step.name()));
        git::export_tree(&self.workspace, &worktree, &self.record.latest)?;
        let outcome = self
            .run_agent(step, agent, worktree.clone(), false, request, schema)
            .await;
        let _ = std::fs::remove_dir_all(&worktree);
        let outcome = outcome?;
        if let Some(reason) = outcome.infrastructure_error {
            let mut executed = Executed::errored(self, step, &reason);
            executed.access = outcome.access;
            return Ok(executed);
        }
        let Some(output) = outcome.output.filter(|_| outcome.succeeded) else {
            let mut executed = Executed::errored(
                self,
                step,
                &format!(
                    "the agent wrote no valid output; its last output was:\n{}",
                    outcome.transcript
                ),
            );
            executed.access = outcome.access;
            return Ok(executed);
        };
        let mut result = self.result(step, StepStatus::Passed, Some(output), None);
        result.fingerprint = Some(fingerprint);
        if matches!(step, Step::Review { .. }) {
            if let Some(id) = self
                .record_findings(agent, target, result.output.as_ref())
                .await?
            {
                result.evidence.push(id);
            }
        }
        Ok(Executed::plain(result, outcome.access))
    }

    /// Stores a review's findings as evidence Struo produced, about the
    /// whole tree of the latest commit.
    async fn record_findings(
        &self,
        agent: &Agent,
        target: Option<&str>,
        output: Option<&Value>,
    ) -> Result<Option<String>> {
        let findings = findings(output);
        let repository = Repository::open(&self.workspace)?;
        let about = repository.about(&self.record.latest, Vec::new())?;
        let concluded_by = ConcludedBy {
            kind: ConcluderKind::Model,
            identity: agent.harness.clone(),
            version: None,
            model: agent.model.clone(),
            served_model: None,
        };
        let mut record = FindingsRecord::new(
            target.map(str::to_string),
            findings,
            concluded_by,
            about,
            self.record.latest.clone(),
            repository.workspace_prefix().to_string(),
        )?;
        record.recorded_by = RecordedBy::Struo;
        let id = record.id.clone();
        struo_core::EvidenceStore::open_workspace(&self.workspace)
            .append_findings(&record)
            .await?;
        Ok(Some(id))
    }

    /// An `edit`: the agent, or a fixed command, changes a worktree of the
    /// latest commit, and Struo commits the result.
    #[allow(
        clippy::too_many_lines,
        reason = "each way an edit can end is one early return, read in order"
    )]
    async fn edit(&self, step: &Step, agent: &Agent, input: &StepInput) -> Result<Executed> {
        let parent = self.record.latest.clone();
        let previous = self
            .record
            .results
            .get(step.name())
            .filter(|result| result.status == StepStatus::Changed)
            .map(|result| json!({"revision": result.revision}));
        let request = self.request(step, input, json!({"previous": previous}));
        let worktree = self
            .scratch
            .join("worktrees")
            .join(super::state::path_component(step.name()));
        git::export_tree(&self.workspace, &worktree, &parent)?;
        let outcome = self
            .run_agent(step, agent, worktree.clone(), true, request, None)
            .await;
        let committed = match &outcome {
            Ok(outcome) if outcome.infrastructure_error.is_none() && outcome.succeeded => {
                git::commit_tree(
                    &self.workspace,
                    &worktree,
                    &parent,
                    &format!("{}: {}", self.record.loop_target, step.name()),
                    &self.record.id,
                )
            }
            _ => Ok(None),
        };
        let _ = std::fs::remove_dir_all(&worktree);
        let outcome = outcome?;
        if let Some(reason) = outcome.infrastructure_error {
            let mut executed = Executed::errored(self, step, &reason);
            executed.access = outcome.access;
            return Ok(executed);
        }
        if !outcome.succeeded {
            let mut executed = Executed::errored(
                self,
                step,
                &format!("the agent failed:\n{}", outcome.transcript),
            );
            executed.access = outcome.access;
            return Ok(executed);
        }
        let access = outcome.access;
        // A function decides itself what an edit without progress means; its
        // `.ok` says so, and the function's own `for` bounds the retries.
        let decides = self.spec.run.is_some();
        let Some(commit) = committed? else {
            if decides {
                let detail = "the step changed nothing".to_string();
                let result = self.result(step, StepStatus::Unchanged, None, Some(detail));
                return Ok(Executed::plain(result, access));
            }
            let first = self.record.retries == 0 && self.record.reasons.is_empty();
            let result = self.result(step, StepStatus::Unchanged, None, None);
            let effect = if first {
                Effect::NothingToChange
            } else {
                Effect::Fail(format!(
                    "`{}` changed nothing after a send-back, so the loop is not making progress",
                    step.name()
                ))
            };
            return Ok(Executed {
                result,
                access,
                effect,
                approved_at: None,
            });
        };
        if let Err(error) = git::check_commit_tree(&self.workspace, &parent, &commit) {
            let result = self.result(step, StepStatus::Failed, None, Some(format!("{error:#}")));
            return Ok(Executed {
                result,
                access,
                effect: Effect::Fail(format!("{error:#}")),
                approved_at: None,
            });
        }
        let tree = git::tree(&self.workspace, &commit)?;
        let mut result = self.result(step, StepStatus::Changed, None, None);
        result.revision.clone_from(&commit);
        let repeated = self.record.produced_trees.contains(&tree);
        if repeated && decides {
            result.detail = Some("the step produced code the run already had".to_string());
        } else if repeated {
            return Ok(Executed {
                result,
                access,
                effect: Effect::Fail(format!(
                    "`{}` produced a tree it already produced, so the loop is not making progress",
                    step.name()
                )),
                approved_at: None,
            });
        }
        let touched = super::engine::protected_paths_touched(self, &parent, &commit)?;
        if !touched.is_empty() {
            return Ok(Executed {
                result,
                access,
                effect: Effect::Fail(format!(
                    "`{}` changed protected paths: {}. Agents may not change the loop's own files, the root manifest, `.struo/`, or the loop's `protected_paths`",
                    step.name(),
                    touched.join(", ")
                )),
                approved_at: None,
            });
        }
        // Only a commit that passed every check is kept: after the run under
        // refs/struo/loops, and for a run keyed by its inputs on a local branch
        // named for the run, which moves only from where the run left it. A
        // run that follows the person's branch never moves it.
        let run_ref = format!("refs/struo/loops/{}", self.record.id);
        let previous = git::git(
            &self.workspace,
            &["rev-parse", "--verify", "--quiet", &run_ref],
        )
        .map_or_else(|_| self.record.start.clone(), |sha| sha.trim().to_string());
        git::git(&self.workspace, &["update-ref", &run_ref, &commit])?;
        if self.record.branch != self.record.key
            && git::current_branch(&self.workspace).as_deref() != Some(self.record.branch.as_str())
        {
            let branch = format!("refs/heads/{}", self.record.branch);
            let old = match git::git(
                &self.workspace,
                &["rev-parse", "--verify", "--quiet", &branch],
            ) {
                Ok(sha) if sha.trim() == previous => Some(previous),
                Ok(_) => None,
                Err(_) => Some("0".repeat(40)),
            };
            let moved = old.is_some_and(|old| {
                git::git(&self.workspace, &["update-ref", &branch, &commit, &old]).is_ok()
            });
            if !moved {
                tracing::warn!(branch = %self.record.branch, "the run's local branch holds other commits; leaving it");
            }
        }
        Ok(Executed {
            result,
            access,
            effect: Effect::NewLatest { commit, tree },
            approved_at: None,
        })
    }

    /// A verb step at the latest commit, through the build graph and the
    /// action cache, in the run's own clean worktree of that commit so the
    /// person's checkout is never written. At a candidate it uses the run's
    /// cache store, so nothing it produces reaches the shared cache; at a
    /// person's commit it uses the shared cache, as `struo test` would.
    #[allow(clippy::too_many_lines)]
    async fn verb(
        &self,
        step: &Step,
        verb: &str,
        targets: &[TargetRef],
        affected: bool,
    ) -> Result<Executed> {
        // A fresh copy every time: tests at an agent's commit are code no
        // person accepted, so Struo never runs git where they wrote.
        let dir = self.scratch.join("verify");
        git::export_tree(&self.workspace, &dir, &self.record.latest)?;
        let (cache, sandbox) = if self.record.latest_is_candidate() {
            (
                struo_cas::CacheProvider::open_local(self.scratch.join("cache")),
                struo_core::SandboxMode::Inputs,
            )
        } else {
            (
                crate::cache_provider::resolve(&self.workspace, &self.xdg)?,
                struo_core::SandboxMode::default(),
            )
        };
        let configuration = struo_frontend::load_workspace_configuration(&dir)?;
        let trigger_configuration = struo_frontend::TriggerConfiguration {
            os: configuration.os.clone(),
            arch: configuration.arch.clone(),
            tokens: configuration.tokens.clone(),
            platform: None,
            flags: BTreeMap::default(),
        };
        let mut ids = Vec::new();
        for target in targets {
            ids.push(match target {
                TargetRef::Label(label) => label.trim_start_matches("//").to_string(),
                TargetRef::Input { input } => {
                    super::template::input_at(&self.record.inputs, input)?
                }
            });
        }
        if affected {
            let changed =
                git::changed_paths(&self.workspace, &self.record.base, &self.record.latest)?;
            if !changed.is_empty() {
                let graph = crate::commands::graph::trigger_configuration(configuration.clone())
                    .load_graph(&dir)?;
                for record in
                    crate::commands::query::test_plan::affected_tests(&dir, &graph, &changed)?
                {
                    if !ids.contains(&record.id) {
                        ids.push(record.id);
                    }
                }
            }
        }
        if ids.is_empty() {
            let result = self.result(step, StepStatus::Passed, Some(json!({"targets": []})), None);
            return Ok(Executed::plain(result, Vec::new()));
        }
        let invocations = ids
            .iter()
            .map(|id| TriggerInvocation {
                target: id.clone(),
                affected: false,
                verb: verb.to_string(),
                configuration: trigger_configuration.clone(),
            })
            .collect::<Vec<_>>();
        let batch = match crate::commands::graph::TriggerBatch::prepare(
            &dir,
            &cache,
            &invocations,
            sandbox,
        )
        .await
        {
            Ok(batch) => batch,
            Err(error) => {
                let detail = bound(&format!("{error:#}"));
                let result = self.result(step, StepStatus::Failed, None, Some(detail));
                return Ok(Executed::plain(result, Vec::new()));
            }
        };
        let outcomes = batch.execute(&dir).await;
        let passed = outcomes.iter().all(|entry| entry["status"] == "passed");
        let mut counts = CacheCounts::default();
        for entry in &outcomes {
            counts.total += 1;
            if entry["result"]["cache"]
                .as_str()
                .is_some_and(|tag| tag.contains("hit"))
            {
                counts.hits += 1;
            }
        }
        let failures = outcomes
            .iter()
            .filter(|entry| entry["status"] != "passed")
            .map(|entry| json!({"target": entry["invocation"]["target"], "error": entry["error"]}))
            .collect::<Vec<_>>();
        let status = if passed {
            StepStatus::Passed
        } else {
            StepStatus::Failed
        };
        let detail =
            (!passed).then(|| bound(&serde_json::to_string_pretty(&failures).unwrap_or_default()));
        let mut result = self.result(
            step,
            status,
            Some(json!({"targets": ids, "failures": failures})),
            detail,
        );
        result.cache = Some(counts);
        Ok(Executed::plain(result, Vec::new()))
    }
}

/// An `edit(command = [...])` as an agent with no prompt and no network.
fn command_agent(argv: &[String]) -> Result<Agent> {
    let (program, rest) = argv.split_first().context("an edit's `command` is empty")?;
    Ok(Agent {
        harness: "command".to_string(),
        program: program.clone(),
        args: rest.to_vec(),
        env: BTreeMap::default(),
        prompt: String::new(),
        model: None,
        pins_model: true,
        upstreams: Vec::new(),
        allow: Vec::new(),
        read_only: Vec::new(),
        home_files: Vec::new(),
        timeout_seconds: 3600,
        memory_mb: 1024,
    })
}

/// The findings in an agent's output at the `blocking` severities.
pub(super) fn open_findings(output: Option<&Value>, blocking: &[String]) -> Vec<Finding> {
    findings(output)
        .into_iter()
        .filter(|finding| {
            let severity = serde_json::to_value(finding.severity)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            blocking.contains(&severity)
        })
        .collect()
}

/// Findings from an agent's output: a list, or an object with `findings`.
fn findings(output: Option<&Value>) -> Vec<Finding> {
    let list = match output {
        Some(Value::Array(_)) => output.cloned(),
        Some(Value::Object(object)) => object.get("findings").cloned(),
        _ => None,
    };
    list.and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn bound(text: &str) -> String {
    if text.len() <= DETAIL_LIMIT {
        return text.to_string();
    }
    let mut end = DETAIL_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[truncated]", &text[..end])
}

/// The JSON Schema a `review` agent's output must match: RFC 0029's
/// findings shape.
const FINDINGS_SCHEMA: &str = r#"{
  "type": "object",
  "required": ["findings"],
  "properties": {
    "findings": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["severity", "message"],
        "properties": {
          "severity": {"enum": ["error", "warning", "note", "none"]},
          "message": {"type": "string"},
          "rule_id": {"type": "string"},
          "key": {"type": "string"},
          "location": {
            "type": "object",
            "properties": {"path": {"type": "string"}, "line": {"type": "integer"}}
          }
        }
      }
    }
  }
}
"#;
