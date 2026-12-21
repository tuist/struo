//! Advances one run of a loop as far as it can: runs steps between
//! boundaries together, decides at each `require`, goes back with reasons,
//! and stops at a finished, failed, or waiting state.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_core::{Attribution, ResourcePool, Xdg};
use struo_frontend::loops::{Condition, LoopSpec, Step};

use super::git;
use super::secrets::Secrets;
use super::state::{now_ms, Reason, RunRecord, RunStatus, RunStore, StepResult, StepStatus};
use super::steps::Executed;
use super::template::Values;

/// A run being advanced, with everything its steps need.
pub(super) struct Run {
    /// The person's checkout. Commits live in its repository.
    pub(super) workspace: PathBuf,
    pub(super) xdg: Xdg,
    /// The run's memory budget; each agent and command step reserves from it.
    pub(super) resources: Arc<ResourcePool>,
    pub(super) spec: LoopSpec,
    /// The loop target's package, workspace-relative.
    pub(super) package: String,
    /// A checkout of the definition revision; the loop's files are read
    /// from here for the run's whole life.
    pub(super) definition: PathBuf,
    pub(super) scratch: PathBuf,
    pub(super) store: RunStore,
    pub(super) secrets: Secrets,
    pub(super) record: RunRecord,
}

/// What a condition says about the latest commit.
pub(super) enum Verdict {
    Holds,
    Fails(Value),
    Pending(String),
}

impl Run {
    pub(super) fn package_dir(&self) -> PathBuf {
        if self.package.is_empty() {
            self.definition.clone()
        } else {
            self.definition.join(&self.package)
        }
    }

    pub(super) fn attribution(&self, step: &str) -> Attribution {
        Attribution {
            run_id: self.record.id.clone(),
            step: step.to_string(),
            attempt: self.record.attempt(step).max(1),
            action_digest: None,
            lease_epoch: 0,
        }
    }

    /// Placeholder values for module commands.
    pub(super) fn values(&self) -> Result<Values<'_>> {
        let summary = self.scratch.join("summary.md");
        std::fs::write(&summary, self.summary())?;
        let mut values = Values::default();
        values.fixed.insert("revision", self.record.latest.clone());
        values.fixed.insert("branch", self.record.branch.clone());
        values.fixed.insert("base", self.record.base_branch.clone());
        values.fixed.insert("run_id", self.record.id.clone());
        values
            .fixed
            .insert("summary", summary.display().to_string());
        values.inputs = Some(&self.record.inputs);
        let outputs = self.scratch.join("outputs");
        values.prefixed.insert(
            "output",
            Box::new(move |step: &str| {
                let result = self
                    .record
                    .results
                    .get(step)
                    .with_context(|| format!("step `{step}` has no output yet"))?;
                std::fs::create_dir_all(&outputs)?;
                let path = outputs.join(format!("{}.json", super::state::path_component(step)));
                std::fs::write(&path, serde_json::to_vec(&result.output)?)?;
                Ok(path.display().to_string())
            }),
        );
        Ok(values)
    }

    /// A Markdown summary of the run, for change request bodies.
    pub(super) fn summary(&self) -> String {
        let mut text = format!(
            "Struo loop `{}` run `{}` at `{}`.\n\n| Step | Result |\n| --- | --- |\n",
            self.record.loop_target,
            self.record.id,
            &self.record.latest[..12.min(self.record.latest.len())]
        );
        for step in &self.spec.steps {
            let status = self
                .record
                .results
                .get(step.name())
                .filter(|result| result.revision == self.record.latest)
                .map_or("not run at this commit".to_string(), |result| {
                    format!("{:?}", result.status).to_lowercase()
                });
            let _ = writeln!(text, "| `{}` | {status} |", step.name());
        }
        text
    }

    /// Runs steps until the run finishes, fails, or must wait.
    pub(super) async fn drive(&mut self) -> Result<()> {
        self.record.status = RunStatus::Running;
        self.record.reason = None;
        while self.record.status == RunStatus::Running {
            if self.record.position >= self.spec.steps.len() {
                self.finish();
                break;
            }
            let step = self.spec.steps[self.record.position].clone();
            if step.is_boundary() {
                self.boundary(&step).await?;
            } else {
                self.group().await?;
            }
            self.store.save(&mut self.record)?;
        }
        if self.record.status == RunStatus::Failed {
            // The failure is final; an action that reports it failing too
            // is recorded, never a reason to run the loop again.
            if let Err(error) = self.on_failure().await {
                self.record
                    .note("on_failure_errored", json!({"error": format!("{error:#}")}));
            }
            self.record.status = RunStatus::Failed;
        }
        self.store.save(&mut self.record)?;
        Ok(())
    }

    fn finish(&mut self) {
        let has_require = self
            .spec
            .steps
            .iter()
            .any(|step| matches!(step, Step::Require { .. }));
        let failed_verb = self.spec.steps.iter().any(|step| {
            matches!(step, Step::Verb { .. })
                && self.result_at_latest(step.name()).is_some_and(|result| {
                    matches!(result.status, StepStatus::Failed | StepStatus::Errored)
                })
        });
        if !has_require && failed_verb {
            self.end(RunStatus::Failed, "a verb step failed at the latest commit");
        } else {
            self.end(RunStatus::Passed, "every step passed");
        }
    }

    pub(super) fn end(&mut self, status: RunStatus, reason: &str) {
        self.record.status = status;
        self.record.reason = Some(reason.to_string());
        self.record.note(status.as_str(), json!({"reason": reason}));
    }

    pub(super) fn result_at_latest(&self, step: &str) -> Option<&StepResult> {
        self.record
            .results
            .get(step)
            .filter(|result| result.revision == self.record.latest)
    }

    /// Runs the steps between this position and the next boundary, each
    /// wave of independent steps at once.
    async fn group(&mut self) -> Result<()> {
        let start = self.record.position;
        let end = self.spec.steps[start..]
            .iter()
            .position(Step::is_boundary)
            .map_or(self.spec.steps.len(), |offset| start + offset);
        let group = self.spec.steps[start..end].to_vec();
        for wave in waves(&group) {
            let mut runnable = Vec::new();
            for step in wave {
                if self.when(&step).await? {
                    *self
                        .record
                        .attempts
                        .entry(step.name().to_string())
                        .or_default() += 1;
                    runnable.push(step);
                } else {
                    self.skip(&step);
                }
            }
            let this = &*self;
            let outcomes =
                futures::future::join_all(runnable.iter().map(|step| this.execute(step))).await;
            for (step, outcome) in runnable.iter().zip(outcomes) {
                let executed = outcome
                    .unwrap_or_else(|error| Executed::errored(self, step, &format!("{error:#}")));
                self.apply(executed);
            }
        }
        if self.record.status == RunStatus::Running {
            self.record.position = end;
        }
        Ok(())
    }

    async fn boundary(&mut self, step: &Step) -> Result<()> {
        if !matches!(step, Step::Require { .. }) && !self.when(step).await? {
            self.skip(step);
            self.record.position += 1;
            return Ok(());
        }
        *self
            .record
            .attempts
            .entry(step.name().to_string())
            .or_default() += 1;
        match step {
            Step::Require {
                name,
                conditions,
                else_back_to,
            } => {
                self.require(name, conditions, else_back_to.as_deref())
                    .await?;
            }
            Step::AskPerson { name, .. } => {
                if let Some(answer) = self.record.answers.get(name).cloned() {
                    let result = self.result(step, StepStatus::Answered, Some(answer), None);
                    self.record.results.insert(name.clone(), result);
                    self.record.position += 1;
                } else {
                    self.wait(&format!(
                        "waiting for an answer to `{name}`; answer with `struo loop answer {} {name} <json>`",
                        self.record.loop_target
                    ));
                }
            }
            Step::Action { .. } => {
                let executed = super::actions::run(self, step).await?;
                self.apply(executed);
                if self.record.status == RunStatus::Running {
                    self.record.position += 1;
                }
            }
            Step::Edit { .. } => {
                let executed = match self.execute(step).await {
                    Ok(executed) => executed,
                    Err(error) => Executed::errored(self, step, &format!("{error:#}")),
                };
                self.apply(executed);
                if self.record.status == RunStatus::Running {
                    self.record.position += 1;
                }
            }
            _ => unreachable!("only boundaries reach here"),
        }
        Ok(())
    }

    pub(super) fn wait(&mut self, reason: &str) {
        self.record.status = RunStatus::Waiting;
        self.record.reason = Some(reason.to_string());
        self.record.note("waiting", json!({"reason": reason}));
    }

    fn skip(&mut self, step: &Step) {
        let result = self.result(step, StepStatus::Skipped, None, None);
        self.record.results.insert(step.name().to_string(), result);
    }

    pub(super) fn result(
        &self,
        step: &Step,
        status: StepStatus,
        output: Option<Value>,
        detail: Option<String>,
    ) -> StepResult {
        StepResult {
            step: step.name().to_string(),
            kind: step.kind().to_string(),
            attempt: self.record.attempt(step.name()),
            status,
            revision: self.record.latest.clone(),
            output,
            detail,
            evidence: Vec::new(),
            fingerprint: None,
            cache: None,
            at_unix_ms: now_ms(),
        }
    }

    /// Records what a step did and follows its effect on the run.
    pub(super) fn apply(&mut self, executed: Executed) {
        self.record.add_access(executed.access);
        if let Some(approved) = executed.approved_at {
            self.record.approved_at = Some(approved);
        }
        self.record.note(
            "step",
            json!({"step": executed.result.step, "status": executed.result.status, "revision": executed.result.revision}),
        );
        let name = executed.result.step.clone();
        self.record.results.insert(name, executed.result);
        match executed.effect {
            super::steps::Effect::None => {}
            super::steps::Effect::NewLatest { commit, tree } => {
                self.record.latest = commit;
                self.record.produced_trees.push(tree);
                self.record.reasons.clear();
            }
            super::steps::Effect::NothingToChange => {
                self.end(RunStatus::NothingToChange, "the first edit changed nothing");
            }
            super::steps::Effect::Fail(reason) => self.end(RunStatus::Failed, &reason),
            super::steps::Effect::Attention(reason) => {
                self.record.status = RunStatus::NeedsAttention;
                self.record.reason = Some(reason.clone());
                self.record
                    .note("needs_attention", json!({"reason": reason}));
            }
            super::steps::Effect::Wait(reason) => self.wait(&reason),
        }
    }

    async fn require(
        &mut self,
        name: &str,
        conditions: &[Condition],
        else_back_to: Option<&str>,
    ) -> Result<()> {
        let mut failures = Vec::new();
        let mut pending = Vec::new();
        let mut read = Vec::new();
        for condition in conditions {
            let verdict = self.evaluate(condition).await?;
            read.push(json!({"condition": condition, "verdict": match &verdict {
                Verdict::Holds => json!("holds"),
                Verdict::Fails(detail) => json!({"fails": detail}),
                Verdict::Pending(why) => json!({"pending": why}),
            }}));
            match verdict {
                Verdict::Holds => {}
                Verdict::Fails(detail) => failures.push(Reason {
                    step: condition_step(condition).unwrap_or_default(),
                    condition: condition_name(condition),
                    detail,
                }),
                Verdict::Pending(why) => pending.push(why),
            }
        }
        self.record.note(
            "require",
            json!({"step": name, "revision": self.record.latest, "read": read}),
        );
        if failures.is_empty() && pending.is_empty() {
            let step = self.spec.step(name).context("require step")?.1.clone();
            let result = self.result(&step, StepStatus::Passed, None, None);
            self.record.results.insert(name.to_string(), result);
            self.record.position += 1;
            return Ok(());
        }
        if failures.is_empty() {
            self.wait(&pending.join("; "));
            return Ok(());
        }
        let Some(target) = else_back_to else {
            self.end(
                RunStatus::Failed,
                &format!("`{name}` failed and has no `else_back_to`"),
            );
            return Ok(());
        };
        if self.record.retries >= self.spec.max_retries {
            self.end(
                RunStatus::Failed,
                &format!(
                    "`{name}` failed after {} send-backs, the loop's `max_retries`",
                    self.record.retries
                ),
            );
            self.record.reasons = failures;
            return Ok(());
        }
        let (index, _) = self
            .spec
            .step(target)
            .with_context(|| format!("`else_back_to` names `{target}`, which is not a step"))?;
        self.record.retries += 1;
        self.record.reasons = failures;
        self.record.position = index;
        self.record.note(
            "send_back",
            json!({"from": name, "to": target, "retries": self.record.retries}),
        );
        Ok(())
    }

    /// Whether a step's `when` holds; pending counts as not holding.
    async fn when(&mut self, step: &Step) -> Result<bool> {
        for condition in step.when() {
            if !matches!(self.evaluate(condition).await?, Verdict::Holds) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per condition keeps every verdict visible in one match"
    )]
    pub(super) async fn evaluate(&mut self, condition: &Condition) -> Result<Verdict> {
        Ok(match condition {
            Condition::Passed { step } => match self.result_at_latest(step) {
                Some(result)
                    if matches!(result.status, StepStatus::Passed | StepStatus::Skipped) =>
                {
                    Verdict::Holds
                }
                Some(result) => Verdict::Fails(json!({
                    "status": result.status,
                    "detail": result.detail,
                })),
                None => Verdict::Fails(json!({"status": "not_run_at_latest"})),
            },
            Condition::Failed { step } => match self.result_at_latest(step) {
                Some(result) if result.status == StepStatus::Failed => Verdict::Holds,
                _ => Verdict::Fails(json!({"status": "did_not_fail"})),
            },
            Condition::Clear { step, blocking } => match self.result_at_latest(step) {
                Some(result) if result.status == StepStatus::Skipped => Verdict::Holds,
                Some(result) => {
                    let open = super::steps::findings(result.output.as_ref())
                        .into_iter()
                        .filter(|finding| {
                            let severity = serde_json::to_value(finding.severity)
                                .ok()
                                .and_then(|value| value.as_str().map(str::to_string))
                                .unwrap_or_default();
                            blocking.contains(&severity)
                        })
                        .collect::<Vec<_>>();
                    if result.status == StepStatus::Errored {
                        Verdict::Fails(json!({"status": "errored", "detail": result.detail}))
                    } else if open.is_empty() {
                        Verdict::Holds
                    } else {
                        Verdict::Fails(json!({"findings": open}))
                    }
                }
                None => Verdict::Fails(json!({"status": "not_run_at_latest"})),
            },
            Condition::Touches { globs } => {
                let changed =
                    git::changed_paths(&self.workspace, &self.record.base, &self.record.latest)?;
                let patterns = globs
                    .iter()
                    .map(|glob| glob::Pattern::new(glob))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .context("a `touches` pattern is not a valid glob")?;
                if changed
                    .iter()
                    .any(|path| patterns.iter().any(|pattern| pattern.matches(path)))
                {
                    Verdict::Holds
                } else {
                    Verdict::Fails(json!({"touched": false}))
                }
            }
            Condition::Answered { step } => {
                if self.record.answers.contains_key(step) {
                    Verdict::Holds
                } else {
                    Verdict::Pending(format!("`{step}` has no answer yet"))
                }
            }
            Condition::AnyOf { conditions } => {
                let mut pending = None;
                let mut failures = Vec::new();
                for condition in conditions {
                    match Box::pin(self.evaluate(condition)).await? {
                        Verdict::Holds => return Ok(Verdict::Holds),
                        Verdict::Fails(detail) => failures.push(detail),
                        Verdict::Pending(why) => pending = Some(why),
                    }
                }
                pending.map_or(
                    Verdict::Fails(json!({"any_of": failures})),
                    Verdict::Pending,
                )
            }
            Condition::Observed {
                name,
                observe,
                approval,
            } => {
                let attribution = self.attribution(name);
                let values = self.values()?;
                let package_dir = self.package_dir();
                let outcome = super::command::run(
                    observe,
                    &values,
                    &self.secrets,
                    &attribution,
                    &package_dir,
                )
                .await;
                drop(values);
                let outcome = match outcome {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        return Ok(Verdict::Pending(format!(
                            "`{name}` could not be observed: {error:#}"
                        )))
                    }
                };
                self.record.add_access(outcome.access);
                if let Some(error) = outcome.error {
                    return Ok(Verdict::Pending(format!(
                        "`{name}` could not be observed: {error}"
                    )));
                }
                let state = outcome
                    .json
                    .as_ref()
                    .and_then(|value| value.get("state"))
                    .and_then(Value::as_str);
                let revision = outcome
                    .json
                    .as_ref()
                    .and_then(|value| value.get("revision"))
                    .and_then(Value::as_str);
                if revision == Some(self.record.latest.as_str()) {
                    match state {
                        Some("holds") => {
                            if *approval {
                                self.record.approved_at = Some(self.record.latest.clone());
                            }
                            Verdict::Holds
                        }
                        Some("fails") => Verdict::Fails(outcome.json.unwrap_or(Value::Null)),
                        _ => Verdict::Pending(format!("`{name}` is pending")),
                    }
                } else {
                    Verdict::Pending(format!(
                        "`{name}` is about another commit than {}",
                        git::short(&self.record.latest)
                    ))
                }
            }
        })
    }

    /// Runs the loop's `on_failure` actions once.
    async fn on_failure(&mut self) -> Result<()> {
        let actions = self.spec.on_failure.clone();
        for step in &actions {
            let executed = super::actions::run(self, step).await?;
            let status = executed.result.status;
            self.record.add_access(executed.access);
            self.record
                .note("on_failure", json!({"step": step.name(), "status": status}));
        }
        Ok(())
    }
}

/// Splits steps between two boundaries into waves: a step waits for the
/// steps of its group its `when` or `sees` names.
fn waves(group: &[Step]) -> Vec<Vec<Step>> {
    let mut wave_of = BTreeMap::<String, usize>::new();
    let mut waves: Vec<Vec<Step>> = Vec::new();
    for step in group {
        let mut wave = 0;
        let mentioned = step
            .sees()
            .iter()
            .cloned()
            .chain(step.when().iter().filter_map(condition_step));
        for name in mentioned {
            if let Some(dependency) = wave_of.get(&name) {
                wave = wave.max(dependency + 1);
            }
        }
        wave_of.insert(step.name().to_string(), wave);
        if waves.len() <= wave {
            waves.resize(wave + 1, Vec::new());
        }
        waves[wave].push(step.clone());
    }
    waves
}

fn condition_step(condition: &Condition) -> Option<String> {
    match condition {
        Condition::Passed { step }
        | Condition::Failed { step }
        | Condition::Clear { step, .. }
        | Condition::Answered { step } => Some(step.clone()),
        _ => None,
    }
}

fn condition_name(condition: &Condition) -> String {
    match condition {
        Condition::Passed { .. } => "passed",
        Condition::Failed { .. } => "failed",
        Condition::Clear { .. } => "clear",
        Condition::Touches { .. } => "touches",
        Condition::Answered { .. } => "answered",
        Condition::AnyOf { .. } => "any_of",
        Condition::Observed { name, .. } => return name.clone(),
    }
    .to_string()
}

/// Paths a commit Struo authored for an agent may not touch.
pub(super) fn protected_paths_touched(run: &Run, from: &str, to: &str) -> Result<Vec<String>> {
    let changed = git::changed_paths(&run.workspace, from, to)?;
    let effects = run
        .spec
        .steps
        .iter()
        .chain(&run.spec.on_failure)
        .filter_map(|step| match step {
            Step::Action { effect, .. } => Some(effect),
            _ => None,
        });
    let patterns = run
        .spec
        .protected_paths
        .iter()
        .chain(effects.flat_map(|effect| &effect.protected_paths))
        .map(|glob| glob::Pattern::new(glob))
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("a `protected_paths` entry is not a valid glob")?;
    let package = (!run.package.is_empty()).then(|| format!("{}/", run.package));
    let referenced = referenced_files(&run.spec);
    Ok(changed
        .into_iter()
        .filter(|path| {
            matches!(path.as_str(), "struo.toml" | "struo.star")
                || path.starts_with(".struo/")
                || package
                    .as_ref()
                    .is_some_and(|prefix| path.starts_with(prefix))
                || (run.package.is_empty() && referenced.contains(path))
                || patterns.iter().any(|pattern| pattern.matches(path))
        })
        .collect())
}

/// The package-relative files a loop's definition reads: prompts and
/// schemas.
fn referenced_files(spec: &LoopSpec) -> std::collections::BTreeSet<String> {
    let mut files = spec
        .inputs
        .values()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for step in spec.steps.iter().chain(&spec.on_failure) {
        match step {
            Step::Edit {
                agent: Some(agent), ..
            }
            | Step::Review { agent, .. } => {
                files.insert(agent.prompt.clone());
            }
            Step::AskAgent { agent, output, .. } => {
                files.insert(agent.prompt.clone());
                files.insert(output.clone());
            }
            Step::AskPerson {
                output: Some(output),
                ..
            } => {
                files.insert(output.clone());
            }
            _ => {}
        }
    }
    files.retain(|file| !file.is_empty());
    files
}

/// Fails unless `dir` is a checkout with nothing modified or untracked.
pub(super) fn require_clean(dir: &Path) -> Result<()> {
    // Steps read commits, never the checkout, so untracked files cannot
    // reach a run; only uncommitted changes to tracked files mean the person
    // is running something other than what they committed.
    let status = git::git(dir, &["status", "--porcelain", "--untracked-files=no"])?;
    if let Some(line) = status.lines().next() {
        bail!(
            "a loop run starts from a clean checkout, but `{}` differs from HEAD; commit or stash it",
            line.get(3..).unwrap_or(line)
        );
    }
    Ok(())
}
