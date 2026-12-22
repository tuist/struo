//! Advances a run whose loop is a function: evaluates the function against
//! the calls the run recorded, runs the calls that have no outcome yet, and
//! evaluates it again, until it returns, fails, or must wait.

use anyhow::{Context, Result};
use serde_json::{json, Map, Value};
use struo_core::{LoopEventKind, LoopWait};
use struo_frontend::loops::{
    Agent, Call, CallKind, CallOutcome, Condition, LoopFunction, Progress, RecordedCall, Step,
};

use super::engine::{wire_reason, Run, Verdict};
use super::git;
use super::grants::{permission_request, Wanted};
use super::state::{Reason, RunStatus, StepResult, StepStatus};
use super::steps::{open_findings, Effect, Executed, StepInput};

impl Run {
    pub(super) async fn drive_function(&mut self, name: &str) -> Result<()> {
        let declared = self
            .record
            .loop_target
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let function = LoopFunction::load(&self.definition, &self.package, declared)?;
        while self.record.status == RunStatus::Running {
            let changed =
                git::changed_paths(&self.workspace, &self.record.base, &self.record.latest)?;
            let latest = self.record.latest.clone();
            match function.advance(
                &self.record.inputs,
                &mut self.record.calls,
                &changed,
                &latest,
            ) {
                Progress::Finished => {
                    self.end(RunStatus::Passed, &format!("`{name}` returned"));
                }
                Progress::Failed(reason) => self.end(RunStatus::Failed, &reason),
                Progress::Pending => self.run_pending().await?,
            }
            self.persist().await?;
        }
        Ok(())
    }

    /// Runs every call without an outcome. Only checks are ever pending
    /// together; any other call is pending alone.
    async fn run_pending(&mut self) -> Result<()> {
        let mut checks = Vec::new();
        for index in 0..self.record.calls.len() {
            if self.record.calls[index].outcome.is_some() {
                continue;
            }
            let call = self.record.calls[index].call.clone();
            let step = call.step().context("a pending call runs a step")?.clone();
            if !self.still_permitted(&step).await? {
                return Ok(());
            }
            let input = StepInput {
                sees: sees(&self.record.calls, &call.sees),
                reasons: reasons(&self.record.calls, &call.feedback),
            };
            self.begin(&call, &step, &input);
            if call.is_check() {
                checks.push((index, step, input));
            } else {
                self.run_call(index, &call, &step, &input).await?;
            }
        }
        for (_, step, _) in &checks {
            self.started(step);
        }
        let this = &*self;
        let outcomes = futures::future::join_all(
            checks
                .iter()
                .map(|(_, step, input)| this.execute(step, input)),
        )
        .await;
        for ((index, step, _), executed) in checks.iter().zip(outcomes) {
            let executed = executed
                .unwrap_or_else(|error| Executed::errored(self, step, &format!("{error:#}")));
            self.settle(*index, step, executed);
        }
        Ok(())
    }

    /// Notes that a call starts, unless an earlier attempt at it already did.
    fn begin(&mut self, call: &Call, step: &Step, input: &StepInput) {
        let name = step.name();
        if self.record.attempt(name) == call.number {
            return;
        }
        self.record.attempts.insert(name.to_string(), call.number);
        if matches!(step, Step::Require { .. }) {
            // An earlier decision says nothing about this one.
            self.record.results.remove(name);
        }
        if !self.record.step_order.iter().any(|known| known == name) {
            self.record.step_order.push(name.to_string());
        }
        if let Some(first) = input.reasons.first() {
            self.record.retries += 1;
            self.emit(LoopEventKind::SentBack {
                from: first.step.clone(),
                to: name.to_string(),
                retries: self.record.retries,
                reasons: input.reasons.iter().map(wire_reason).collect(),
            });
            self.record.note(
                "send_back",
                json!({"from": first.step, "to": name, "retries": self.record.retries}),
            );
        }
    }

    async fn run_call(
        &mut self,
        index: usize,
        call: &Call,
        step: &Step,
        input: &StepInput,
    ) -> Result<()> {
        match (&call.kind, step) {
            (CallKind::Permission { agents, .. }, _) => {
                let wanted = wanted(step).context("a permission names who grants it")?;
                let request = permission_request(self, &wanted, agents, call.number);
                match self.check_request(&wanted, request).await? {
                    Verdict::Pending(reason) => {
                        self.wait_on(LoopWait::Grant, &wanted.name, &reason);
                    }
                    _ => self.conclude(index, step, StepStatus::Passed, None),
                }
            }
            (_, Step::Require { conditions, .. }) => {
                for condition in conditions {
                    match self.evaluate(condition).await? {
                        Verdict::Holds => {}
                        Verdict::Fails(detail) => {
                            // A refusal takes back an earlier approval of the
                            // same commit.
                            if matches!(condition, Condition::Observed { approval: true, .. }) {
                                self.record.approved_at = None;
                            }
                            self.conclude(index, step, StepStatus::Failed, Some(detail));
                            return Ok(());
                        }
                        Verdict::Pending(reason) => {
                            self.wait_on(LoopWait::Condition, step.name(), &reason);
                            return Ok(());
                        }
                    }
                }
                self.conclude(index, step, StepStatus::Passed, None);
            }
            (_, Step::AskPerson { question, .. }) => self.ask_person(index, call, step, question),
            (_, Step::Action { effect, .. }) => {
                if effect.push && self.edits_changed_nothing()? {
                    self.end(RunStatus::NothingToChange, "no edit changed anything");
                    return Ok(());
                }
                let approved = self.record.approved_at.as_ref() == Some(&self.record.latest);
                if needs_approval(step) && !approved {
                    self.end(
                        RunStatus::Failed,
                        &format!(
                            "`{}` needs a person's approval of {}, the latest commit; call it after `wait_for_approval()` returned a result that is `.ok`",
                            step.name(),
                            git::short(&self.record.latest)
                        ),
                    );
                    return Ok(());
                }
                self.started(step);
                let executed = super::actions::run(self, step).await?;
                self.settle(index, step, executed);
            }
            _ => {
                self.started(step);
                let executed = self
                    .execute(step, input)
                    .await
                    .unwrap_or_else(|error| Executed::errored(self, step, &format!("{error:#}")));
                self.settle(index, step, executed);
            }
        }
        Ok(())
    }

    fn ask_person(&mut self, index: usize, call: &Call, step: &Step, question: &str) {
        let key = call.key();
        let given = self.record.answers.get(&key);
        if let Some(answer) = given.and_then(parse_answer) {
            let status = StepStatus::Answered;
            let output = given.cloned();
            let result = self.result(step, status, output, None);
            let revision = result.revision.clone();
            self.apply(Executed::plain(result, Vec::new()));
            self.record.calls[index].outcome = Some(CallOutcome {
                ok: answer.ok,
                revision,
                output: None,
                reason: (!answer.ok).then(|| json!({"answer": "no", "note": answer.note})),
                note: answer.note,
            });
            return;
        }
        let refused = if given.is_some() {
            format!("the last answer was not one: {ANSWER_FORM}. ")
        } else {
            String::new()
        };
        let how = if self.server.is_some() {
            format!("a person answers `{key}` with yes or no on the server")
        } else {
            format!(
                "answer with `struo loop answer {} {key} yes`, or `no --note \"why\"`",
                self.record.loop_target
            )
        };
        self.wait_on(
            LoopWait::Answer,
            &key,
            &format!("waiting for an answer to `{key}`: {question} {refused}({how})"),
        );
    }

    /// Records a wait's or a permission's end.
    fn conclude(&mut self, index: usize, step: &Step, status: StepStatus, reason: Option<Value>) {
        let detail = reason.as_ref().map(ToString::to_string);
        let result = self.result(step, status, None, detail);
        let revision = result.revision.clone();
        self.apply(Executed::plain(result, Vec::new()));
        self.record.calls[index].outcome = Some(CallOutcome {
            ok: status == StepStatus::Passed,
            revision,
            output: None,
            note: None,
            reason,
        });
    }

    /// Records what a step did. A step that errored or needs a person's look
    /// keeps no outcome, so the next `struo run` tries it again.
    fn settle(&mut self, index: usize, step: &Step, executed: Executed) {
        let finished = matches!(executed.effect, Effect::None | Effect::NewLatest { .. });
        let outcome = finished.then(|| outcome(step, &executed.result));
        self.apply(executed);
        self.record.calls[index].outcome = outcome;
    }

    /// Whether the run edited its code and ended with what it started from.
    fn edits_changed_nothing(&self) -> Result<bool> {
        let edited = self
            .record
            .calls
            .iter()
            .any(|call| matches!(call.call.step(), Some(Step::Edit { .. })));
        Ok(edited
            && git::tree(&self.workspace, &self.record.latest)?
                == git::tree(&self.workspace, &self.record.start)?)
    }

    /// Before an agent starts: reads each permission that covers it again,
    /// and waits when a person took it back.
    async fn still_permitted(&mut self, step: &Step) -> Result<bool> {
        let Some(agent) = agent(step) else {
            return Ok(true);
        };
        let mut seen = Vec::new();
        let mut covering = Vec::new();
        for recorded in self.record.calls.iter().rev() {
            let CallKind::Permission { step, agents } = &recorded.call.kind else {
                continue;
            };
            let Some(wanted) = wanted(step) else {
                continue;
            };
            if seen.contains(&wanted.name) {
                continue;
            }
            seen.push(wanted.name.clone());
            if agents.contains(agent) {
                covering.push((wanted, agents.clone(), recorded.call.number));
            }
        }
        for (wanted, agents, number) in covering {
            let request = permission_request(self, &wanted, &agents, number);
            if let Verdict::Pending(reason) = self.check_request(&wanted, request).await? {
                self.wait_on(LoopWait::Grant, &wanted.name, &reason);
                return Ok(false);
            }
        }
        Ok(true)
    }
}

const ANSWER_FORM: &str = "answer `yes` or `no`, or {\"ok\": false, \"note\": \"why\"}";

/// A person's answer to a function's question.
pub(super) struct Answer {
    ok: bool,
    note: Option<String>,
}

/// Reads `yes`, `no`, a boolean, or an object with `ok` and `note`. Any other
/// text is no answer: `not yet` must never count as a yes.
pub(super) fn parse_answer(value: &Value) -> Option<Answer> {
    let ok = |value: &Value| match value {
        Value::Bool(ok) => Some(*ok),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(true),
            "no" | "false" => Some(false),
            _ => None,
        },
        _ => None,
    };
    match value {
        Value::Object(fields) => Some(Answer {
            ok: ok(fields.get("ok")?)?,
            note: match fields.get("note") {
                None | Some(Value::Null) => None,
                Some(Value::String(note)) => Some(note.clone()),
                Some(_) => return None,
            },
        }),
        _ => Some(Answer {
            ok: ok(value)?,
            note: None,
        }),
    }
}

/// Checks a local answer against the question the run waits on, by call.
pub(super) fn check_answer(
    record: &super::state::RunRecord,
    step: &str,
    answer: &Value,
) -> Result<()> {
    let Some(question) = record.question() else {
        anyhow::bail!("the run is not waiting for an answer");
    };
    let key = question.call.key();
    if key != step {
        anyhow::bail!("the run waits for an answer to `{key}`, not to `{step}`");
    }
    if parse_answer(answer).is_none() {
        anyhow::bail!("{ANSWER_FORM}");
    }
    Ok(())
}

/// The question a waiting run asks, with what its person should read first.
pub(super) fn question(record: &super::state::RunRecord) -> Option<Value> {
    let recorded = record.question()?;
    let Some(Step::AskPerson { question, .. }) = recorded.call.step() else {
        return None;
    };
    Some(json!({
        "step": recorded.call.key(),
        "question": question,
        "sees": sees(&record.calls, &recorded.call.sees),
    }))
}

fn agent(step: &Step) -> Option<&Agent> {
    match step {
        Step::Edit { agent, .. } => agent.as_ref(),
        Step::Review { agent, .. } | Step::AskAgent { agent, .. } => Some(agent),
        _ => None,
    }
}

fn needs_approval(step: &Step) -> bool {
    matches!(step, Step::Action { effect, without_approval, .. } if effect.merges || !without_approval)
}

fn wanted(step: &Step) -> Option<Wanted> {
    let Step::Require { conditions, .. } = step else {
        return None;
    };
    conditions.iter().find_map(|condition| match condition {
        Condition::Granted { name, by, for_run } => Some(Wanted {
            name: name.clone(),
            by: by.clone(),
            for_run: *for_run,
        }),
        _ => None,
    })
}

/// What a finished step tells the function.
fn outcome(step: &Step, result: &StepResult) -> CallOutcome {
    let status = || json!({"status": result.status, "detail": result.detail});
    let reason = match step {
        Step::Review { .. } => {
            let open = open_findings(
                result.output.as_ref(),
                &["error".to_string(), "warning".to_string()],
            );
            (!open.is_empty()).then(|| json!({"findings": open}))
        }
        Step::Verb { .. } => (result.status != StepStatus::Passed).then(status),
        // A detail says that the edit made no progress.
        Step::Edit { .. } => result.detail.is_some().then(status),
        _ => None,
    };
    CallOutcome {
        ok: reason.is_none(),
        revision: result.revision.clone(),
        output: result.output.clone(),
        note: None,
        reason,
    }
}

/// The results a step sees, by step name, or by call when two share a name.
fn sees(calls: &[RecordedCall], indices: &[usize]) -> Map<String, Value> {
    let mut seen = Map::new();
    for recorded in indices.iter().filter_map(|index| calls.get(*index)) {
        let (Some(step), Some(outcome)) = (recorded.call.step(), &recorded.outcome) else {
            continue;
        };
        let name = if seen.contains_key(step.name()) {
            recorded.call.key()
        } else {
            step.name().to_string()
        };
        seen.insert(
            name,
            json!({"ok": outcome.ok, "output": outcome.output, "note": outcome.note}),
        );
    }
    seen
}

/// Why the results a step receives as feedback are not ok.
fn reasons(calls: &[RecordedCall], indices: &[usize]) -> Vec<Reason> {
    indices
        .iter()
        .filter_map(|index| calls.get(*index))
        .filter_map(|recorded| {
            let step = recorded.call.step()?;
            let detail = recorded.outcome.as_ref()?.reason.clone()?;
            let condition = match step {
                Step::Verb { .. } => "passed",
                Step::Review { .. } => "clear",
                Step::Edit { .. } => "changed",
                _ => "ok",
            };
            Some(Reason {
                step: step.name().to_string(),
                condition: condition.to_string(),
                detail,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_answer;
    use serde_json::json;

    #[test]
    fn only_a_clear_yes_or_no_is_an_answer() {
        let read = |value| parse_answer(&value).map(|answer| (answer.ok, answer.note));
        assert_eq!(read(json!("Yes")), Some((true, None)));
        assert_eq!(read(json!(false)), Some((false, None)));
        assert_eq!(
            read(json!({"ok": "no", "note": "use the cache"})),
            Some((false, Some("use the cache".to_string())))
        );
        for unclear in [
            json!("not yet"),
            json!("Go ahead"),
            json!({"note": "yes"}),
            json!(1),
        ] {
            assert_eq!(read(unclear.clone()), None, "{unclear}");
        }
    }
}
