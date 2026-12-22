//! Runs an action: something outside the repository, reconciled with its
//! destination through the module's `observe` before `apply`, so running it
//! twice does what running it once does.

use anyhow::Result;
use serde_json::{json, Value};
use struo_frontend::loops::Step;

use super::command::CommandOutcome;
use super::engine::Run;
use super::git;
use super::state::StepStatus;
use super::steps::{Effect, Executed};

#[allow(
    clippy::too_many_lines,
    reason = "approval, protected paths, push, observe, apply, and observe again read in order"
)]
pub(super) async fn run(run: &Run, step: &Step) -> Result<Executed> {
    let Step::Action {
        name,
        effect,
        without_approval,
        ..
    } = step
    else {
        anyhow::bail!("`{}` is not an action", step.name());
    };
    let needs_approval = effect.merges || !without_approval;
    if needs_approval && run.record.approved_at.as_deref() != Some(run.record.latest.as_str()) {
        let result = run.result(step, StepStatus::Skipped, None, None);
        return Ok(Executed {
            result,
            access: Vec::new(),
            effect: Effect::Wait(format!(
                "`{name}` needs an approval of {} that a module observed; add a `require` with an approval before it",
                git::short(&run.record.latest)
            )),
            approved_at: None,
        });
    }
    if run.record.latest_is_candidate() {
        let touched =
            super::engine::protected_paths_touched(run, &run.record.start, &run.record.latest)?;
        if !touched.is_empty() {
            let result = run.result(step, StepStatus::Failed, None, None);
            return Ok(Executed {
                result,
                access: Vec::new(),
                effect: Effect::Fail(format!(
                    "the run's commits change protected paths ({}), so `{name}` will not act on them",
                    touched.join(", ")
                )),
                approved_at: None,
            });
        }
    }
    // A worker that lost the run's lease must not change anything outside
    // the repository, so it confirms the lease before pushing and applying.
    run.save_on_server(false).await?;
    if effect.push {
        git::push(
            &run.workspace,
            &run.record.latest,
            &run.record.branch,
            run.record.branch != run.record.key,
        )?;
    }
    let attribution = run.attribution(name);
    let values = run.values(name)?;
    let package_dir = run.package_dir();
    let mut access = Vec::new();
    let observe = || {
        super::command::run(
            &effect.observe,
            &values,
            &run.secrets,
            &attribution,
            &package_dir,
        )
    };
    let first = observe().await?;
    access.extend(first.access.clone());
    if let Some(error) = &first.error {
        return Ok(attention(
            run,
            step,
            name,
            format!("could not observe: {error}"),
            access,
        ));
    }
    if done(&first) {
        let result = run.result(step, StepStatus::Done, first.json, None);
        return Ok(Executed::plain(result, access));
    }
    run.save_on_server(false).await?;
    let applied = super::command::run(
        &effect.apply,
        &values,
        &run.secrets,
        &attribution,
        &package_dir,
    )
    .await?;
    access.extend(applied.access.clone());
    // Whatever apply said, the destination decides what happened.
    let after = observe().await?;
    access.extend(after.access.clone());
    if after.error.is_none() && done(&after) {
        let result = run.result(
            step,
            StepStatus::Done,
            Some(json!({"applied": applied.json, "observed": after.json})),
            None,
        );
        return Ok(Executed::plain(result, access));
    }
    let said = match (&applied.error, &after.error) {
        (Some(error), _) => error.clone(),
        (None, Some(error)) => format!("success, but observing afterwards failed: {error}"),
        (None, None) if applied.success => "success".to_string(),
        (None, None) => applied.stderr.clone(),
    };
    let detail = format!(
        "`{name}` ran, but its destination does not show the intended state. apply said: {said}"
    );
    Ok(attention(run, step, name, detail, access))
}

/// The action could not tell whether its destination changed, so a person
/// looks before anything runs again.
fn attention(
    run: &Run,
    step: &Step,
    name: &str,
    detail: String,
    access: Vec<super::state::AccessRecord>,
) -> Executed {
    tracing::warn!(step = %name, "loop action needs attention");
    let result = run.result(step, StepStatus::Failed, None, Some(detail.clone()));
    Executed {
        result,
        access,
        effect: Effect::Attention(detail),
        approved_at: None,
    }
}

fn done(outcome: &CommandOutcome) -> bool {
    outcome.success
        && outcome
            .json
            .as_ref()
            .and_then(|value| value.get("done"))
            .and_then(Value::as_bool)
            == Some(true)
}
