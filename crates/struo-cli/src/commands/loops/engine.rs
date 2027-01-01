//! Advances one run of a loop as far as it can: runs steps between
//! boundaries together, decides at each `require`, goes back with reasons,
//! and stops at a finished, failed, or waiting state.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_core::{
    Attribution, LoopEvent, LoopEventKind, LoopReason, LoopWait, ResourcePool, RunEventBus, Xdg,
};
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
    /// For a loop function, every `.star` file it comes from.
    pub(super) function_files: BTreeSet<String>,
    /// A checkout of the definition revision; the loop's files are read
    /// from here for the run's whole life.
    pub(super) definition: PathBuf,
    pub(super) scratch: PathBuf,
    pub(super) store: RunStore,
    pub(super) secrets: Secrets,
    pub(super) record: RunRecord,
    /// The server whose lease this process holds, for runs a server started.
    pub(super) server: Option<super::server::LoopServer>,
    pub(super) lease_epoch: u64,
    /// Where loop events go, when the run reports to a server.
    pub(super) bus: Option<RunEventBus>,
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
            lease_epoch: self.lease_epoch,
        }
    }

    pub(super) fn emit(&self, kind: LoopEventKind) {
        if let Some(bus) = &self.bus {
            bus.publish(struo_core::RunEvent::Loop(Box::new(LoopEvent {
                at_epoch_ms: i64::try_from(now_ms()).unwrap_or_default(),
                loop_run_id: self.record.id.clone(),
                kind,
            })));
        }
    }

    /// Saves the run's state. A run a server started saves it on the server
    /// too, under this process's lease, and stops when the lease was lost.
    pub(super) async fn persist(&mut self) -> Result<()> {
        self.store.save(&mut self.record)?;
        self.save_on_server(false).await
    }

    pub(super) async fn save_on_server(&self, release: bool) -> Result<()> {
        let Some(server) = &self.server else {
            return Ok(());
        };
        server
            .save(
                &self.record.id,
                self.lease_epoch,
                serde_json::to_string(&self.record)?,
                self.record.status.as_str(),
                release,
            )
            .await
    }

    /// Placeholder values for module commands.
    pub(super) fn values(&self, step: &str) -> Result<Values<'_>> {
        let summary = self.scratch.join("summary.md");
        std::fs::write(&summary, self.summary())?;
        let mut values = Values::default();
        values.fixed.insert("revision", self.record.latest.clone());
        values.fixed.insert("branch", self.record.branch.clone());
        values.fixed.insert("base", self.record.base_branch.clone());
        values.fixed.insert("run_id", self.record.id.clone());
        // Every round of a `steps` loop repeats the same action; each call
        // in a function is its own.
        let call = if self.spec.run.is_some() {
            self.record.attempt(step)
        } else {
            0
        };
        let id = blake3::hash(format!("{}\0{step}\0{call}", self.record.id).as_bytes());
        values
            .fixed
            .insert("call_id", id.to_hex()[..16].to_string());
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
        let names: Vec<&str> = if self.spec.run.is_some() {
            self.record.step_order.iter().map(String::as_str).collect()
        } else {
            self.spec.steps.iter().map(Step::name).collect()
        };
        for name in names {
            let status = self
                .record
                .results
                .get(name)
                .filter(|result| result.revision == self.record.latest)
                .map_or("not run at this commit".to_string(), |result| {
                    format!("{:?}", result.status).to_lowercase()
                });
            let _ = writeln!(text, "| `{name}` | {status} |");
        }
        text
    }

    /// Runs steps until the run finishes, fails, or must wait.
    pub(super) async fn drive(&mut self) -> Result<()> {
        self.record.status = RunStatus::Running;
        self.record.reason = None;
        self.emit(LoopEventKind::RunAdvanced {
            loop_target: self.record.loop_target.clone(),
            key: self.record.key.clone(),
            definition_revision: self.record.definition_revision.clone(),
            revision: self.record.latest.clone(),
            lease_epoch: self.lease_epoch,
        });
        if let Some(function) = self.spec.run.clone() {
            self.drive_function(&function).await?;
        }
        while self.record.status == RunStatus::Running {
            if self.record.position >= self.spec.steps.len() {
                self.finish();
                break;
            }
            let step = self.spec.steps[self.record.position].clone();
            if !matches!(step, Step::Require { .. }) && !self.guarded(self.record.position).await? {
                break;
            }
            if step.is_boundary() {
                self.boundary(&step).await?;
            } else {
                self.group().await?;
            }
            self.persist().await?;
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
        self.persist().await?;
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
                // A grant revoked while the group runs stops its next wave;
                // the group runs again from its start once it is granted.
                let index = self
                    .spec
                    .step(step.name())
                    .map_or(start, |(index, _)| index);
                if !self.guarded(index).await? {
                    return Ok(());
                }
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
            for step in &runnable {
                self.started(step);
            }
            let inputs = runnable
                .iter()
                .map(|step| (step, self.step_input(step)))
                .collect::<Vec<_>>();
            let this = &*self;
            let outcomes = futures::future::join_all(
                inputs.iter().map(|(step, input)| this.execute(step, input)),
            )
            .await;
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
                let seen = Value::Object(self.step_input(step).sees).to_string();
                let seen = blake3::hash(seen.as_bytes()).to_hex().to_string();
                if self
                    .record
                    .answer_seen
                    .get(name)
                    .is_some_and(|answered| *answered != seen)
                {
                    self.record.answers.remove(name);
                    self.record.answer_seen.remove(name);
                    self.record.note("answer_outdated", json!({"step": name}));
                }
                if let Some(answer) = self.record.answers.get(name).cloned() {
                    self.record.answer_seen.insert(name.clone(), seen);
                    let result = self.result(step, StepStatus::Answered, Some(answer), None);
                    self.record.results.insert(name.clone(), result);
                    self.record.position += 1;
                } else {
                    let how = if self.server.is_some() {
                        "a person answers it on the server".to_string()
                    } else {
                        format!(
                            "answer with `struo loop answer {} {} <json>{}`",
                            super::shell_word(&self.record.loop_target),
                            super::shell_word(name),
                            super::input_hint(&self.spec, &self.record)
                        )
                    };
                    self.wait_on(
                        LoopWait::Answer,
                        name,
                        &format!("waiting for an answer to `{name}`; {how}"),
                    );
                }
            }
            Step::Action { .. } => {
                self.started(step);
                let executed = super::actions::run(self, step).await?;
                self.apply(executed);
                if self.record.status == RunStatus::Running {
                    self.record.position += 1;
                }
            }
            Step::Edit { .. } => {
                self.started(step);
                let executed = match self.execute(step, &self.step_input(step)).await {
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

    pub(super) fn wait_on(&mut self, kind: LoopWait, on: &str, reason: &str) {
        self.record.status = RunStatus::Waiting;
        self.record.reason = Some(reason.to_string());
        self.record.note("waiting", json!({"reason": reason}));
        self.emit(LoopEventKind::Waiting {
            kind,
            on: on.to_string(),
        });
    }

    pub(super) fn started(&self, step: &Step) {
        self.emit(LoopEventKind::StepStarted {
            subject: self.attribution(step.name()),
            revision: self.record.latest.clone(),
        });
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
        let cache = executed.result.cache.as_ref();
        self.emit(LoopEventKind::StepCompleted {
            subject: self.attribution(&name),
            status: serde_json::to_value(executed.result.status)
                .ok()
                .and_then(|status| status.as_str().map(str::to_string))
                .unwrap_or_default(),
            revision: executed.result.revision.clone(),
            actions: cache.map_or(0, |cache| u32::try_from(cache.total).unwrap_or(u32::MAX)),
            actions_cached: cache.map_or(0, |cache| u32::try_from(cache.hits).unwrap_or(u32::MAX)),
        });
        self.record.results.insert(name.clone(), executed.result);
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
            super::steps::Effect::Wait(reason) => {
                self.wait_on(LoopWait::Condition, &name, &reason);
            }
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
        let mut waits_for_grant = None;
        let mut read = Vec::new();
        let index = self.record.position;
        self.bind_guard(index);
        for condition in conditions {
            let verdict = if let Condition::Granted { name, by, for_run } = condition {
                let wanted = super::grants::Wanted {
                    name: name.clone(),
                    by: by.clone(),
                    for_run: *for_run,
                };
                let verdict = self.check_grant(index, &wanted).await?;
                if matches!(verdict, Verdict::Pending(_)) {
                    waits_for_grant.get_or_insert_with(|| name.clone());
                }
                verdict
            } else {
                self.evaluate(condition).await?
            };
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
            match waits_for_grant {
                Some(grant) => self.wait_on(LoopWait::Grant, &grant, &pending.join("; ")),
                None => self.wait_on(LoopWait::Condition, name, &pending.join("; ")),
            }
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
        self.emit(LoopEventKind::SentBack {
            from: name.to_string(),
            to: target.to_string(),
            retries: self.record.retries,
            reasons: failures.iter().map(wire_reason).collect(),
        });
        self.record.reasons = failures;
        self.record.position = index;
        // Steps a grant guards start again from a new commit, which the
        // grant has not covered yet.
        if let Some(require) = super::grants::guard_of(&self.spec, index) {
            self.bind_guard(require);
        }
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
                    let open = super::steps::open_findings(result.output.as_ref(), blocking);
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
            // The validator allows `granted` only directly in a `require`,
            // which decides it before it reaches here.
            Condition::Granted { name, .. } => Verdict::Fails(
                json!({"error": format!("granted(\"{name}\") is only valid directly in a require")}),
            ),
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
                let values = self.values(name)?;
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

/// A reason as a server sees it: names, finding keys, and severities.
pub(super) fn wire_reason(reason: &Reason) -> LoopReason {
    let findings = reason.detail["findings"]
        .as_array()
        .map_or_default(|findings| {
            findings
                .iter()
                .map(|finding| {
                    let text =
                        |field: &str| finding[field].as_str().unwrap_or_default().to_string();
                    (text("key"), text("severity"))
                })
                .collect()
        });
    LoopReason {
        step: reason.step.clone(),
        condition: reason.condition.clone(),
        findings,
    }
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
        Condition::Observed { name, .. } | Condition::Granted { name, .. } => return name.clone(),
    }
    .to_string()
}

/// Paths a commit Struo authored for an agent may not touch.
pub(super) fn protected_paths_touched(run: &Run, from: &str, to: &str) -> Result<Vec<String>> {
    let changed = git::changed_paths(&run.workspace, from, to)?;
    let effects = known_steps(run).filter_map(|step| match step {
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
    let referenced = referenced_files(run);
    Ok(changed
        .into_iter()
        .filter(|path| {
            path == struo_frontend::STARLARK_BUILD_FILE_NAME
                || path.starts_with(".struo/")
                || package
                    .as_ref()
                    .is_some_and(|prefix| path.starts_with(prefix))
                || run.function_files.contains(path)
                || (run.package.is_empty() && referenced.contains(path))
                || patterns.iter().any(|pattern| pattern.matches(path))
        })
        .collect())
}

/// The steps the loop's definition lists, or that its function called so far.
fn known_steps(run: &Run) -> impl Iterator<Item = &Step> {
    let called = run.record.calls.iter().filter_map(|call| call.call.step());
    run.spec
        .steps
        .iter()
        .chain(&run.spec.on_failure)
        .chain(called)
}

/// The package-relative files a loop's definition reads: prompts and
/// schemas.
fn referenced_files(run: &Run) -> BTreeSet<String> {
    let mut files = run.spec.inputs.values().cloned().collect::<BTreeSet<_>>();
    for step in known_steps(run) {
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
