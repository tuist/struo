//! Grants: a person's permission for what the steps after a
//! `require(granted(...))` can do. A grant guards the steps up to the next
//! `require`, binds to the commit those steps started from, and is read
//! again before each of them, so a revoked grant stops the next one and a
//! send-back into them asks again.

use anyhow::Result;
use serde_json::{json, Value};
use struo_core::{LoopEventKind, LoopWait};
use struo_events_client::proto::CheckLoopGrantRequest;
use struo_frontend::loops::{Agent, Condition, LoopSpec, Step};

use super::engine::{Run, Verdict};
use super::state::{now_ms, Grant, GrantRequest};

/// One `granted` condition: its name, the role that may give it, and
/// whether it covers the whole run.
#[derive(Debug, Clone)]
pub(super) struct Wanted {
    pub(super) name: String,
    pub(super) by: String,
    pub(super) for_run: bool,
}

/// The `granted` conditions of the `require` at `index`.
pub(super) fn of_require(spec: &LoopSpec, index: usize) -> Vec<Wanted> {
    let Some(Step::Require { conditions, .. }) = spec.steps.get(index) else {
        return Vec::new();
    };
    conditions
        .iter()
        .filter_map(|condition| match condition {
            Condition::Granted { name, by, for_run } => Some(Wanted {
                name: name.clone(),
                by: by.clone(),
                for_run: *for_run,
            }),
            _ => None,
        })
        .collect()
}

/// The `require` that guards the step at `index`: the nearest one before it
/// with no other `require` between them, when it holds `granted` conditions.
pub(super) fn guard_of(spec: &LoopSpec, index: usize) -> Option<usize> {
    if matches!(spec.steps.get(index), Some(Step::Require { .. })) {
        return None;
    }
    let require = spec.steps[..index]
        .iter()
        .rposition(|step| matches!(step, Step::Require { .. }))?;
    (!of_require(spec, require).is_empty()).then_some(require)
}

/// What the steps a grant guards can do, by name only: hosts, secrets,
/// actions, and what each agent sees. Everything comes from the definition,
/// never from what an agent wrote.
fn guarded_steps(spec: &LoopSpec, require: usize) -> Vec<Value> {
    let end = spec.steps[require + 1..]
        .iter()
        .position(|step| matches!(step, Step::Require { .. }))
        .map_or(spec.steps.len(), |offset| require + 1 + offset);
    let inputs: Vec<&String> = spec.inputs.keys().collect();
    spec.steps[require + 1..end]
        .iter()
        .map(|step| {
            let mut entry = json!({
                "step": step.name(),
                "kind": step.kind(),
                "may_run": !step.when().is_empty(),
            });
            let agent = match step {
                Step::Edit { agent, .. } => agent.as_ref(),
                Step::Review { agent, .. } | Step::AskAgent { agent, .. } => Some(agent),
                _ => None,
            };
            if let Some(agent) = agent {
                entry["agent"] = agent_entry(agent, &inputs);
                entry["agent"]["sees_steps"] = json!(step.sees());
            }
            if let Step::Edit {
                command: Some(argv),
                ..
            } = step
            {
                entry["command"] = json!(argv.first());
            }
            if let Step::Action { effect, .. } = step {
                let mut secrets: Vec<Value> = effect
                    .observe
                    .secrets
                    .values()
                    .chain(effect.apply.secrets.values())
                    .map(secret_entry)
                    .collect();
                secrets.sort_by_key(ToString::to_string);
                secrets.dedup();
                entry["action"] = json!({
                    "pushes": effect.push,
                    "merges": effect.merges,
                    "secrets": secrets,
                    "sees_steps": step.sees(),
                });
            }
            entry
        })
        .collect()
}

/// What an agent reaches, by name only.
fn agent_entry(agent: &Agent, inputs: &[&String]) -> Value {
    json!({
        "harness": agent.harness,
        "model": agent.model,
        "sends_to": agent.upstreams.iter().map(|upstream| &upstream.url).collect::<Vec<_>>(),
        "allow": agent.allow,
        "secrets": agent.upstreams.iter().map(|upstream| secret_entry(&upstream.secret)).collect::<Vec<_>>(),
        "sees_inputs": inputs,
    })
}

/// A secret by name, with the kinds of source it may come from, never a
/// reference into them.
fn secret_entry(secret: &struo_core::SecretSpec) -> Value {
    json!({
        "name": secret.name,
        "sources": secret
            .sources
            .iter()
            .map(|source| serde_json::to_value(source).ok().and_then(|value| value["kind"].as_str().map(str::to_string)))
            .collect::<Vec<_>>(),
    })
}

/// The request for `wanted` and its digest. A grant holds only for a
/// request with the same digest.
fn request(run: &Run, require: usize, wanted: &Wanted) -> (Value, String) {
    let commit = (!wanted.for_run).then(|| {
        run.record
            .guard_commits
            .get(&wanted.name)
            .unwrap_or(&run.record.latest)
            .clone()
    });
    let request = json!({
        "run": run.record.id,
        "loop": run.record.loop_target,
        "grant": wanted.name,
        "role": wanted.by,
        "definition_revision": run.record.definition_revision,
        "commit": commit,
        "steps": guarded_steps(&run.spec, require),
    });
    with_digest(request)
}

/// The request of a function's `permission(...)`: the agents it covers, for
/// this one call. A run that starts again from a commit a person made asks
/// again.
pub(super) fn permission_request(
    run: &Run,
    wanted: &Wanted,
    agents: &[Agent],
    call: u32,
) -> (Value, String) {
    let inputs: Vec<&String> = run.spec.inputs.keys().collect();
    with_digest(json!({
        "run": run.record.id,
        "loop": run.record.loop_target,
        "grant": wanted.name,
        "role": wanted.by,
        "definition_revision": run.record.definition_revision,
        "commit": run.record.start,
        "call": call,
        "steps": agents
            .iter()
            .map(|agent| json!({"kind": "agent", "prompt": agent.prompt, "agent": agent_entry(agent, &inputs)}))
            .collect::<Vec<_>>(),
    }))
}

fn with_digest(request: Value) -> (Value, String) {
    let digest = format!(
        "blake3:{}",
        blake3::hash(request.to_string().as_bytes()).to_hex()
    );
    (request, digest)
}

impl Run {
    /// Whether `wanted` holds for the steps after the `require` at `require`.
    pub(super) async fn check_grant(&mut self, require: usize, wanted: &Wanted) -> Result<Verdict> {
        let request = request(self, require, wanted);
        self.check_request(wanted, request).await
    }

    /// Whether a person granted `wanted` for exactly this request.
    pub(super) async fn check_request(
        &mut self,
        wanted: &Wanted,
        (request, digest): (Value, String),
    ) -> Result<Verdict> {
        let granted_by = if let Some(server) = self.server.clone() {
            let state = server
                .check_grant(CheckLoopGrantRequest {
                    loop_run_id: self.record.id.clone(),
                    lease_epoch: self.lease_epoch,
                    name: wanted.name.clone(),
                    role: wanted.by.clone(),
                    digest: digest.clone(),
                    request_json: request.to_string(),
                })
                .await?;
            state.granted.then(|| {
                self.record.grants.insert(
                    wanted.name.clone(),
                    Grant {
                        digest: digest.clone(),
                        by: state.granted_by.clone(),
                        provenance: "server".to_string(),
                        at_unix_ms: u64::try_from(state.granted_at_epoch_ms).unwrap_or_default(),
                    },
                );
                state.granted_by
            })
        } else {
            self.record
                .grants
                .get(&wanted.name)
                .filter(|grant| grant.digest == digest && grant.provenance == "local")
                .map(|grant| grant.by.clone())
        };
        if let Some(granted_by) = granted_by {
            if self.record.grant_requests.remove(&wanted.name).is_some() {
                self.record.note(
                    "granted",
                    json!({"grant": wanted.name, "by": granted_by, "digest": digest}),
                );
            }
            self.emit(LoopEventKind::GrantObserved {
                name: wanted.name.clone(),
                digest,
                granted_by,
            });
            return Ok(Verdict::Holds);
        }
        let new = self
            .record
            .grant_requests
            .get(&wanted.name)
            .is_none_or(|pending| pending.digest != digest);
        if new {
            self.record.grant_requests.insert(
                wanted.name.clone(),
                GrantRequest {
                    role: wanted.by.clone(),
                    digest: digest.clone(),
                    request: request.clone(),
                },
            );
            self.emit(LoopEventKind::GrantRequested {
                name: wanted.name.clone(),
                role: wanted.by.clone(),
                digest,
                request_json: request.to_string(),
            });
        }
        let how = if self.server.is_some() {
            format!(
                "a person with the role `{}` grants it on the server",
                wanted.by
            )
        } else {
            format!(
                "grant it with `struo loop grant {} {}{}`",
                super::shell_word(&self.record.loop_target),
                super::shell_word(&wanted.name),
                super::input_hint(&self.spec, &self.record)
            )
        };
        Ok(Verdict::Pending(format!(
            "waiting for the grant `{}`; {how}",
            wanted.name
        )))
    }

    /// Before a step the grants of a `require` guard: reads each grant again
    /// and waits when one no longer holds. Returns whether the step may run.
    pub(super) async fn guarded(&mut self, index: usize) -> Result<bool> {
        let Some(require) = guard_of(&self.spec, index) else {
            return Ok(true);
        };
        for wanted in of_require(&self.spec, require) {
            if let Verdict::Pending(reason) = self.check_grant(require, &wanted).await? {
                self.wait_on(LoopWait::Grant, &wanted.name, &reason);
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Binds the grants of the `require` at `require` to the latest commit,
    /// for a `require` being decided or a send-back into the steps it guards.
    pub(super) fn bind_guard(&mut self, require: usize) {
        for wanted in of_require(&self.spec, require) {
            self.record
                .guard_commits
                .insert(wanted.name, self.record.latest.clone());
        }
    }
}

/// Records a grant a person gives at this machine's terminal.
pub(super) fn grant_locally(
    record: &mut super::state::RunRecord,
    name: &str,
    by: &str,
) -> Result<GrantRequest> {
    if record.server {
        anyhow::bail!(
            "a server started this run, so only a person on the server can grant `{name}`"
        );
    }
    let Some(pending) = record.grant_requests.get(name).cloned() else {
        let waiting: Vec<&String> = record.grant_requests.keys().collect();
        anyhow::bail!(
            "the run is not waiting for the grant `{name}`{}",
            if waiting.is_empty() {
                String::new()
            } else {
                format!(
                    "; it waits for {}",
                    waiting
                        .iter()
                        .map(|name| format!("`{name}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
    };
    record.grants.insert(
        name.to_string(),
        Grant {
            digest: pending.digest.clone(),
            by: by.to_string(),
            provenance: "local".to_string(),
            at_unix_ms: now_ms(),
        },
    );
    record.note(
        "granted_locally",
        json!({"grant": name, "by": by, "digest": pending.digest}),
    );
    Ok(pending)
}

#[cfg(test)]
mod tests {
    use super::{guard_of, of_require};
    use struo_frontend::loops::LoopSpec;

    #[test]
    fn a_grant_guards_the_steps_up_to_the_next_require() {
        let spec: LoopSpec = serde_json::from_value(serde_json::json!({
            "steps": [
                {"step": "verb", "name": "lint", "verb": "lint"},
                {"step": "require", "name": "ask", "conditions": [
                    {"condition": "passed", "step": "lint"},
                    {"condition": "granted", "name": "send", "by": "maintainers"},
                ]},
                {"step": "edit", "name": "write", "command": ["true"]},
                {"step": "verb", "name": "test", "verb": "test"},
                {"step": "require", "name": "check", "conditions": [
                    {"condition": "passed", "step": "test"},
                ], "else_back_to": "write"},
                {"step": "verb", "name": "build", "verb": "build"},
            ],
        }))
        .unwrap();
        let guards: Vec<Option<usize>> = (0..spec.steps.len())
            .map(|index| guard_of(&spec, index))
            .collect();
        // Not the require itself, nor anything after the next require.
        assert_eq!(guards, [None, None, Some(1), Some(1), None, None]);
        let wanted = of_require(&spec, 1);
        assert_eq!(wanted.len(), 1);
        assert_eq!(wanted[0].name, "send");
        assert!(of_require(&spec, 4).is_empty());
    }
}
