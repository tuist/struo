//! Loop runs a server keeps: starting one at a commit, continuing or
//! answering it, the worker that advances it under the server's lease, and
//! the activation record the server reads loops from.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_core::{ResourceLimits, Xdg};
use struo_events_client::proto::{LoopActivation, LoopRunHandle, LoopRunLease};
use struo_frontend::loops::LoopSpec;

use super::server::LoopServer;
use super::state::{RunRecord, RunStatus, RunStore};
use super::{definition_digest, drive_reported, git, new_record, open_run, report};

/// Asks the server to start a run of `id` at `at`.
pub(crate) async fn start(
    workspace: &Path,
    xdg: &Xdg,
    id: &str,
    at: &str,
    inputs: &Value,
    restart: bool,
) -> Result<Value> {
    let id = id.trim_start_matches("//");
    let commit = git::git(
        workspace,
        &["rev-parse", "--verify", &format!("{at}^{{commit}}")],
    )
    .with_context(|| format!("`{at}` is not a commit in this repository"))?;
    if let Some((_, spec)) = super::find_loop(workspace, id)? {
        super::check_inputs(&spec, inputs, id)?;
    }
    let server = LoopServer::connect(workspace, xdg).await?;
    let request_id = uuid::Uuid::now_v7().to_string();
    let handle = server
        .start(id, commit.trim(), inputs, &request_id, restart)
        .await?;
    Ok(handle_value(&handle))
}

pub(crate) async fn continue_run(workspace: &Path, xdg: &Xdg, run: &str) -> Result<Value> {
    let server = LoopServer::connect(workspace, xdg).await?;
    Ok(handle_value(&server.continue_run(run).await?))
}

pub(crate) async fn answer(
    workspace: &Path,
    xdg: &Xdg,
    run: &str,
    step: &str,
    answer: &Value,
) -> Result<Value> {
    let server = LoopServer::connect(workspace, xdg).await?;
    Ok(handle_value(&server.answer(run, step, answer).await?))
}

fn handle_value(handle: &LoopRunHandle) -> Value {
    json!({
        "run": handle.loop_run_id,
        "key": handle.key,
        "definition_revision": handle.definition_revision,
        "status": handle.status,
        "status_url": handle.status_url,
    })
}

/// Advances the server's run `run_id` as its worker: takes the lease with
/// the single-use launch token in `launch_token_file`, reads the rules from
/// the run's definition revision, checks the run's commit, writes the state
/// back after every step with the lease's worker token, and gives the lease
/// back.
pub(crate) async fn work(
    workspace: &Path,
    xdg: &Xdg,
    run_id: &str,
    launch_token_file: &Path,
    limits: ResourceLimits,
    output: crate::cli::Output,
) -> Result<Value> {
    super::require_repository_root(workspace)?;
    hide_memory()?;
    let launch_token = take_launch_token(launch_token_file)?;
    let launcher = LoopServer::connect_as(workspace, xdg, Some(launch_token)).await?;
    let lease = launcher.acquire(run_id).await?;
    if lease.worker_token.is_empty() {
        bail!("the server leased run `{run_id}` without a worker token; it needs to mint one per run and epoch");
    }
    // Every later call, and the run's event stream, uses the worker token,
    // which only this process holds and only this run and epoch accept.
    let server = launcher.with_token(&lease.worker_token)?;
    crate::live_run_reporter::use_token(lease.worker_token.clone());
    if lease.fenced {
        server
            .save(
                run_id,
                lease.lease_epoch,
                lease.state_json.clone(),
                "fenced",
                true,
            )
            .await?;
        return Ok(json!({
            "run": run_id,
            "status": "fenced",
            "reason": "an activation changed the loop's definition; restart the run to use the new rules",
        }));
    }
    for (what, revision) in [
        ("commit", &lease.commit),
        ("definition revision", &lease.definition_revision),
    ] {
        git::git(
            workspace,
            &["cat-file", "-e", &format!("{revision}^{{commit}}")],
        )
        .with_context(|| {
            format!("the run's {what} `{revision}` is not in this repository; fetch it first")
        })?;
    }
    // The loop's rules come from the activated definition, never from the
    // commit the run checks, so the worker loads its graph there.
    let head = git::head(workspace)?;
    if head != lease.definition_revision {
        bail!(
            "the worker must check out the run's definition revision `{}`, but HEAD is `{}`; run `git checkout --detach {}` first",
            lease.definition_revision,
            git::short(&head),
            lease.definition_revision
        );
    }
    let (target, spec) = super::find_loop(workspace, &lease.loop_target)?.with_context(|| {
        format!(
            "`{}` is not a loop at the definition revision",
            lease.loop_target
        )
    })?;
    let digest = definition_digest(workspace, &head, &target.label.package, &spec)?;
    if !lease.definition_digest.is_empty() && lease.definition_digest != digest {
        bail!(
            "this worker reads different rules for `{}` than the server activated (digest {} here, {} activated); run the same Struo version and configuration that published the activation",
            lease.loop_target,
            digest,
            lease.definition_digest
        );
    }
    let mut record = lease_record(workspace, &lease, &target.label.id, &spec, digest)?;
    if record.status.is_final() {
        server
            .save(
                run_id,
                lease.lease_epoch,
                serde_json::to_string(&record)?,
                record.status.as_str(),
                true,
            )
            .await?;
        return Ok(report(&record));
    }
    let store = RunStore::new(workspace);
    store.save(&mut record)?;
    let run = open_run(
        workspace,
        xdg,
        &target,
        spec,
        store,
        record,
        limits,
        Some((server, lease.lease_epoch)),
    )?;
    let value = drive_reported(run, workspace, output).await?;
    if value["status"] == RunStatus::Fenced.as_str() {
        tracing::warn!(run = %run_id, "loop run fenced while a worker advanced it");
    }
    Ok(value)
}

/// The run's record from the lease: its saved state, or a new record for a
/// run no worker has advanced yet, with the answers people gave on the
/// server.
fn lease_record(
    workspace: &Path,
    lease: &LoopRunLease,
    loop_target: &str,
    spec: &LoopSpec,
    digest: String,
) -> Result<RunRecord> {
    let mut record = if lease.state_json.is_empty() {
        let inputs: Value =
            serde_json::from_str(&lease.inputs_json).context("the run's inputs are not JSON")?;
        let mut record = new_record(
            workspace,
            loop_target,
            &lease.key,
            spec,
            digest,
            (&lease.definition_revision, &lease.commit),
            inputs,
            false,
        )?;
        record.id.clone_from(&lease.loop_run_id);
        record.server = true;
        record
    } else {
        let record: RunRecord = serde_json::from_str(&lease.state_json)
            .context("the run's saved state is not valid")?;
        if record.id != lease.loop_run_id || !record.server {
            bail!("the server returned state that belongs to another run");
        }
        if record.definition_digest != digest {
            bail!("the run's definition digest differs from the definition revision's; the server should have fenced it");
        }
        record
    };
    if !lease.answers_json.is_empty() {
        let answers: std::collections::BTreeMap<String, Value> =
            serde_json::from_str(&lease.answers_json).context("the run's answers are not JSON")?;
        for (step, answer) in answers {
            if record.answers.get(&step) != Some(&answer) {
                record.answer_seen.remove(&step);
            }
            record.answers.insert(step, answer);
        }
    }
    Ok(record)
}

/// Reads the launch token and deletes its file, so nothing the worker starts
/// later can find it. The server accepts it once, so a copy is useless
/// after the lease is taken.
fn take_launch_token(path: &Path) -> Result<String> {
    let token = std::fs::read_to_string(path)
        .with_context(|| format!("reading the launch token at {}", path.display()))?;
    std::fs::remove_file(path).with_context(|| {
        format!(
            "removing the launch token at {}; the worker needs a file it may delete",
            path.display()
        )
    })?;
    let token = token.trim().to_string();
    if token.is_empty() {
        bail!("the launch token at {} is empty", path.display());
    }
    Ok(token)
}

/// Keeps other processes of the same user, such as the steps this worker
/// starts, from reading its memory and the worker token in it.
fn hide_memory() -> Result<()> {
    #[cfg(target_os = "linux")]
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .context("making the worker's memory unreadable to its steps")?;
    Ok(())
}

/// The data-only record of every loop at `HEAD`, which a server reads so it
/// never evaluates project code: each loop's input schemas, key path, and
/// definition digest. With `publish`, uploads it as `HEAD`'s activation.
pub(crate) async fn activation(workspace: &Path, xdg: &Xdg, publish: bool) -> Result<Value> {
    super::require_repository_root(workspace)?;
    let head = git::head(workspace)?;
    let configuration = struo_frontend::load_workspace_configuration(workspace)?;
    let graph =
        crate::commands::graph::trigger_configuration(configuration).load_graph(workspace)?;
    let mut loops = Vec::new();
    let mut warnings = Vec::new();
    for target in graph.into_iter().filter(|target| target.kind == "loop") {
        let spec = LoopSpec::from_attrs(&target.attrs).map_err(|error| {
            anyhow::anyhow!(
                "loop `{}` has attributes Struo cannot read: {error}",
                target.label.id
            )
        })?;
        if !["", struo_frontend::WORKFLOWS_PACKAGE].contains(&target.label.package.as_str()) {
            warnings.push(format!(
                "`struo query workflows` does not list `{}`, so a host that asks which workflows this repository has will not find it; move it to `{}/`",
                target.label.id,
                struo_frontend::WORKFLOWS_PACKAGE
            ));
        }
        let mut schemas = serde_json::Map::new();
        for (name, path) in &spec.inputs {
            let file = if target.label.package.is_empty() {
                path.clone()
            } else {
                format!("{}/{path}", target.label.package)
            };
            let text = git::git(workspace, &["show", &format!("{head}:{file}")])
                .with_context(|| format!("reading the schema `{file}` for input `{name}`"))?;
            let schema: Value = serde_json::from_str(&text)
                .with_context(|| format!("the schema `{file}` is not JSON"))?;
            schemas.insert(name.clone(), schema);
        }
        loops.push(LoopActivation {
            loop_target: target.label.id.clone(),
            input_schemas_json: Value::Object(schemas).to_string(),
            key_path: spec.key.clone().unwrap_or_default(),
            definition_digest: definition_digest(workspace, &head, &target.label.package, &spec)?,
        });
    }
    if publish {
        LoopServer::connect(workspace, xdg)
            .await?
            .publish_activation(&head, loops.clone())
            .await?;
    }
    Ok(json!({
        "revision": head,
        "published": publish,
        "loops": loops.iter().map(|activation| json!({
            "loop": activation.loop_target,
            "inputs": serde_json::from_str::<Value>(&activation.input_schemas_json).unwrap_or_default(),
            "key": activation.key_path,
            "definition_digest": activation.definition_digest,
        })).collect::<Vec<_>>(),
        "warnings": warnings,
    }))
}
