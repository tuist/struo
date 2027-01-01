//! Loops: `struo run <loop>` starts or continues a run of a `loop`
//! target, and `struo loop` and `struo query loop-*` answer, rebase, and
//! inspect runs.

mod actions;
mod agent;
mod command;
mod engine;
mod function;
pub(crate) mod git;
mod grants;
mod remote;
mod secrets;
mod server;
mod state;
mod steps;
mod template;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{bail, Context, Result};
use jsonschema::error::ValidationErrorKind;
use serde_json::{json, Value};
use struo_core::{ResourceLimits, Xdg};
use struo_frontend::loops::{LoopFunction, LoopSpec};
use struo_frontend::GraphTarget;

pub(crate) use remote::{activation, answer as answer_on_server, continue_run, start, work};

use engine::Run;
use state::{now_ms, RunRecord, RunStatus, RunStore, RUN_SCHEMA};

/// The loop target `id`, or `None` when the target is not a loop. An id names
/// a target the root manifest declares, and only one it does not declare needs
/// the whole graph.
pub(crate) fn find_loop(workspace: &Path, id: &str) -> Result<Option<(GraphTarget, LoopSpec)>> {
    let id = id.trim_start_matches("//");
    let declared = struo_frontend::load_declared_targets(workspace)?
        .into_iter()
        .find(|target| target.id() == id);
    let target = if let Some(target) = declared {
        struo_frontend::graph_from_targets(&[target]).pop()
    } else {
        let configuration = struo_frontend::load_workspace_configuration(workspace)?;
        crate::commands::graph::trigger_configuration(configuration)
            .load_graph(workspace)?
            .into_iter()
            .find(|target| target.label.id == id)
    };
    let Some(target) = target else {
        return Ok(None);
    };
    if target.kind != "loop" {
        return Ok(None);
    }
    let spec = LoopSpec::from_attrs(&target.attrs).map_err(|error| {
        anyhow::anyhow!("loop `{id}` has attributes Struo cannot read: {error}")
    })?;
    Ok(Some((target, spec)))
}

/// Parses `--input name=value` pairs; a value is JSON, `@path` to a JSON
/// file, or else a string.
pub(crate) fn parse_inputs(pairs: &[String]) -> Result<Value> {
    let mut inputs = serde_json::Map::new();
    for pair in pairs {
        let (name, value) = pair.split_once('=').with_context(|| {
            format!(
                "`--input {pair}` needs the form `name=value`, such as `--input issue=@issue.json`"
            )
        })?;
        let value = if let Some(path) = value.strip_prefix('@') {
            let bytes = std::fs::read(path).with_context(|| format!("reading `{path}`"))?;
            serde_json::from_slice(&bytes).with_context(|| format!("`{path}` is not JSON"))?
        } else {
            match serde_json::from_str(value) {
                // `12e4567` can be a commit, and JSON would rewrite it.
                Ok(Value::Number(number)) if number.to_string() != value => {
                    Value::String(value.to_string())
                }
                Ok(parsed) => parsed,
                Err(_) => Value::String(value.to_string()),
            }
        };
        inputs.insert(name.to_string(), value);
    }
    Ok(Value::Object(inputs))
}

/// The run's key: the loop's `key` read from the inputs, or the branch.
fn run_key(workspace: &Path, spec: &LoopSpec, inputs: &Value) -> Result<(String, bool)> {
    match &spec.key {
        Some(path) => {
            let key = template::input_at(inputs, path)?;
            if key.trim().is_empty() {
                bail!("the loop's key `{path}` is empty in these inputs; a run needs a key that names it");
            }
            Ok((key, false))
        }
        None => match git::current_branch(workspace) {
            Some(branch) => Ok((branch, true)),
            None => bail!("this loop has no `key`, so runs follow the current branch, but HEAD is detached; check out a branch or give the loop a `key`"),
        },
    }
}

// Only the key belongs in a prompt. The saved run already holds the rest
// of the inputs, which may include private issue text or file contents.
fn key_input(spec: &LoopSpec, record: &RunRecord) -> Value {
    let Some(path) = &spec.key else {
        return json!({});
    };
    let value = path
        .split('.')
        .fold(&record.inputs, |value, part| &value[part]);
    path.split('.')
        .rev()
        .fold(value.clone(), |value, part| json!({ (part): value }))
}

fn shell_word(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn input_hint(spec: &LoopSpec, record: &RunRecord) -> String {
    let input = key_input(spec, record);
    let Some((name, value)) = input.as_object().and_then(|map| map.iter().next()) else {
        return String::new();
    };
    let pair = format!("{name}={value}").replace('`', "\\u0060");
    format!(" --input {}", shell_word(&pair))
}

fn check_inputs(spec: &LoopSpec, inputs: &Value, id: &str) -> Result<()> {
    let given = inputs
        .as_object()
        .map_or_default(|map| map.keys().cloned().collect::<Vec<_>>());
    for name in &given {
        if !spec.inputs.contains_key(name) {
            bail!(
                "loop `{id}` has no input `{name}`; it takes {}",
                if spec.inputs.is_empty() {
                    "no inputs".to_string()
                } else {
                    spec.inputs
                        .keys()
                        .map(|key| format!("`{key}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            );
        }
    }
    for name in spec.inputs.keys() {
        if !given.contains(name) {
            bail!("loop `{id}` needs `--input {name}=<json or @file>`");
        }
    }
    Ok(())
}

fn input_schemas(
    workspace: &Path,
    revision: &str,
    package: &str,
    spec: &LoopSpec,
) -> Result<Value> {
    let mut schemas = serde_json::Map::new();
    for (name, path) in &spec.inputs {
        let file = if package.is_empty() {
            path.clone()
        } else {
            format!("{package}/{path}")
        };
        let text = git::git(
            workspace,
            &["cat-file", "blob", &format!("{revision}:{file}")],
        )
        .with_context(|| format!("reading the schema `{file}` for input `{name}`"))?;
        let schema = serde_json::from_str(&text)
            .with_context(|| format!("the schema `{file}` is not JSON"))?;
        schemas.insert(name.clone(), schema);
    }
    Ok(Value::Object(schemas))
}

fn validate_inputs(
    workspace: &Path,
    revision: &str,
    target: &GraphTarget,
    spec: &LoopSpec,
    inputs: &Value,
) -> Result<()> {
    let id = &target.label.id;
    check_inputs(spec, inputs, id)?;
    let schemas = input_schemas(workspace, revision, &target.label.package, spec)?;
    for (name, path) in &spec.inputs {
        let validator = jsonschema::validator_for(&schemas[name]).map_err(|error| {
            anyhow::anyhow!("loop `{id}` input `{name}` has an invalid schema `{path}`: {error}")
        })?;
        let value = &inputs[name];
        if let Err(error) = validator.validate(value) {
            // `--input version=2.1` reads as a number, and the saved run and
            // its key hold it as one, so a schema for the text accepts it too.
            let scalar = value.is_number() || value.is_boolean() || value.is_null();
            let wants_text = matches!(
                error.kind(),
                ValidationErrorKind::Type { .. }
                    | ValidationErrorKind::Enum { .. }
                    | ValidationErrorKind::Constant { .. }
                    | ValidationErrorKind::AnyOf { .. }
                    | ValidationErrorKind::OneOfNotValid { .. }
            );
            if scalar && wants_text && validator.is_valid(&Value::String(value.to_string())) {
                continue;
            }
            bail!(
                "loop `{id}` input `{name}{}` does not match schema `{path}`: {}",
                error.instance_path(),
                error.masked()
            );
        }
    }
    Ok(())
}

/// The digest of a loop's definition at `revision`: the spec, the loop's
/// package files, and the root manifest. A loop function also depends on the
/// files it loads and on the step helpers it calls.
fn definition_digest(
    workspace: &Path,
    revision: &str,
    package: &str,
    spec: &LoopSpec,
) -> Result<String> {
    let mut args = vec!["ls-tree", "-r", revision, "--", "struo.star"];
    if !package.is_empty() {
        args.push(package);
    }
    let files = function_files(workspace, spec)?;
    args.extend(files.iter().map(String::as_str));
    if package.is_empty() {
        args.extend(spec.inputs.values().map(String::as_str));
    }
    let listing = git::git(workspace, &args)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(serde_json::to_string(spec)?.as_bytes());
    hasher.update(b"\0");
    hasher.update(listing.as_bytes());
    if spec.run.is_some() {
        for source in LoopSpec::helper_sources() {
            hasher.update(b"\0");
            hasher.update(source.as_bytes());
        }
    }
    Ok(format!("blake3:{}", hasher.finalize().to_hex()))
}

/// Every `.star` file a loop function comes from; none for a `steps` loop.
fn function_files(root: &Path, spec: &LoopSpec) -> Result<BTreeSet<String>> {
    if spec.run.is_none() {
        return Ok(BTreeSet::new());
    }
    Ok(LoopFunction::files(root)?)
}

/// Commits, protected paths, and the steps' copies of the code are all paths
/// from the repository root, so the workspace must be that root.
pub(crate) fn require_repository_root(workspace: &Path) -> Result<()> {
    let prefix = git::git(workspace, &["rev-parse", "--show-prefix"])?;
    if !prefix.trim().is_empty() {
        bail!(
            "loops run from a workspace at the root of its Git repository, but this one is in `{}`; move the workspace's `struo.star` to the repository root",
            prefix.trim().trim_end_matches('/')
        );
    }
    Ok(())
}

/// Starts the run of `id` for these inputs, or continues it.
#[allow(clippy::too_many_lines)]
pub(crate) async fn advance(
    workspace: &Path,
    xdg: &Xdg,
    id: &str,
    inputs: Value,
    limits: ResourceLimits,
    output: crate::cli::Output,
) -> Result<Value> {
    engine::require_clean(workspace)?;
    require_repository_root(workspace)?;
    let (target, spec) = find_loop(workspace, id)?.with_context(|| {
        format!("`{id}` is not a loop target; list loops with `struo query targets --kind loop`")
    })?;
    let id = target.label.id.clone();
    let (key, branch_keyed) = run_key(workspace, &spec, &inputs)?;
    let head = git::head(workspace)?;
    let digest = definition_digest(workspace, &head, &target.label.package, &spec)?;
    let store = RunStore::new(workspace);
    let mut lock = store.lock(&id, &key)?;
    let _guard = lock
        .try_write()
        .context("another process is advancing this run")?;
    let existing = store.load(&id, &key)?;
    if !existing.as_ref().is_some_and(|record| {
        (!record.status.is_final() || spec.key.is_some())
            && record.definition_digest == digest
            && inputs == key_input(&spec, record)
    }) {
        validate_inputs(workspace, &head, &target, &spec, &inputs)?;
    }
    if let Some(record) = existing.as_ref().filter(|record| record.server) {
        bail!(
            "a server keeps the run of `{id}` for `{key}`, so only its worker advances it; continue it with `struo loop continue {}`",
            record.id
        );
    }
    let mut record = match existing {
        Some(mut record) if !record.status.is_final() => {
            if record.definition_digest == digest {
                validate_inputs(
                    workspace,
                    &record.definition_revision,
                    &target,
                    &spec,
                    &record.inputs,
                )?;
                if branch_keyed && head != record.latest && head != record.start {
                    // A commit the person made is checked from the first
                    // step, like any other new commit, and is a candidate
                    // only when it holds commits a run produced.
                    record.start_is_candidate =
                        git::holds_run_commits(workspace, &record.base, &head)?;
                    record.start.clone_from(&head);
                    record.latest.clone_from(&head);
                    record.position = 0;
                    record.reasons.clear();
                    if spec.run.is_some() {
                        // The function starts over, and so do its questions.
                        record.calls.clear();
                        record.answers.clear();
                        record.attempts.clear();
                    }
                    record.note("adopted", json!({"revision": head}));
                }
                record
            } else {
                record.status = RunStatus::Fenced;
                record.reason =
                    Some("the loop's definition changed; a new run replaces this one".to_string());
                cleanup(&store, &record);
                store.save(&mut record)?;
                new_record(
                    workspace,
                    &id,
                    &key,
                    &spec,
                    digest,
                    (&head, &head),
                    inputs,
                    branch_keyed,
                )?
            }
        }
        Some(record)
            if record.definition_digest == digest
                && (!branch_keyed || head == record.start || head == record.latest) =>
        {
            let mut value = report(&record);
            if let Some(path) = spec.key.as_ref().filter(|_| head != record.latest) {
                let mut command = format!("struo run {}", shell_word(&id));
                for name in spec.inputs.keys() {
                    let _ = write!(
                        command,
                        " --input {}=@new-{}.json",
                        shell_word(name),
                        shell_word(name)
                    );
                }
                value["hint"] = json!(format!(
                    "Showing the previous result. This run checked {}, and HEAD is now {}. To check HEAD, use another value for `{path}` in the input files and run `{command}`, or leave `key` out of the loop.",
                    git::short(&record.latest), git::short(&head)
                ));
            }
            return Ok(value);
        }
        _ => new_record(
            workspace,
            &id,
            &key,
            &spec,
            digest,
            (&head, &head),
            inputs,
            branch_keyed,
        )?,
    };
    store.save(&mut record)?;
    let run = open_run(workspace, xdg, &target, spec, store, record, limits, None)?;
    drive_reported(run, workspace, output).await
}

/// Everything a run's steps need, around its record.
#[allow(clippy::too_many_arguments)]
fn open_run(
    workspace: &Path,
    xdg: &Xdg,
    target: &GraphTarget,
    spec: LoopSpec,
    store: RunStore,
    record: RunRecord,
    limits: ResourceLimits,
    lease: Option<(server::LoopServer, u64)>,
) -> Result<Run> {
    let scratch = store.scratch(&record.id);
    std::fs::create_dir_all(&scratch)?;
    let definition = scratch.join("definition");
    // Exported afresh on every advance, so nothing a step wrote there since
    // the last one survives.
    git::export_tree(workspace, &definition, &record.definition_revision)?;
    let secrets = secrets::Secrets::load(
        &definition,
        &secrets::user_config_path(xdg),
        vec![workspace.to_path_buf(), scratch.clone()],
    )?;
    let (server, lease_epoch) = match lease {
        Some((server, epoch)) => (Some(server), epoch),
        None => (None, 0),
    };
    let function_files = function_files(&definition, &spec)?;
    Ok(Run {
        function_files,
        workspace: workspace.to_path_buf(),
        xdg: xdg.clone(),
        // Agents reserve from the command's own budget, beside the verb
        // steps that run with them.
        resources: crate::dispatch::resource_pool(&limits)
            .unwrap_or_else(|| std::sync::Arc::new(struo_core::ResourcePool::new(limits))),
        spec,
        package: target.label.package.clone(),
        definition,
        scratch,
        store,
        secrets,
        record,
        server,
        lease_epoch,
        bus: None,
    })
}

/// Advances `run` and reports it to the configured server, when there is
/// one, as its own run on the event stream.
async fn drive_reported(
    mut run: Run,
    workspace: &Path,
    output: crate::cli::Output,
) -> Result<Value> {
    let bus = struo_core::RunEventBus::new(1024);
    let reporter = crate::live_run_reporter::spawn(
        &bus,
        workspace,
        run.xdg.clone(),
        crate::cache_provider::account(workspace),
        crate::cache_provider::project(workspace),
        output,
    )
    .await;
    if reporter.supports(struo_core::LOOP_RUNS_FEATURE) {
        run.bus = Some(bus.clone());
    }
    // The event stream sends secret reads only to servers that take them.
    run.secrets.bus = Some(bus.clone());
    crate::bus_events::run_started(
        &bus,
        &run.record.loop_target,
        i64::try_from(now_ms()).unwrap_or_default(),
    );
    tracing::info!(run = %run.record.id, loop_target = %run.record.loop_target, key = %run.record.key, "advancing loop run");
    let driven = run.drive().await;
    let failure = driven.err();
    let mut saved = Ok(());
    if let Some(error) = &failure {
        run.record.status = RunStatus::NeedsAttention;
        run.record.reason = Some(format!("{error:#}"));
        saved = run.store.save(&mut run.record);
    }
    // A worker gives the lease back whenever it stops, unless it lost it,
    // so the next worker can continue the run.
    let lost_lease = failure
        .as_ref()
        .is_some_and(anyhow::Error::is::<server::LeaseLost>);
    let released = if run.server.is_some() && !lost_lease {
        run.save_on_server(true).await
    } else {
        Ok(())
    };
    crate::bus_events::run_completed(
        &bus,
        match run.record.status {
            RunStatus::Failed | RunStatus::NeedsAttention => 1,
            _ => 0,
        },
    );
    reporter.finish().await;
    if run.record.status.is_final() {
        cleanup(&run.store, &run.record);
    }
    if lost_lease {
        return Err(failure.expect("a lost lease is a failure"));
    }
    saved?;
    released?;
    Ok(report(&run.record))
}

/// One branch name segment for `value`: the value itself when Git takes it
/// as is, or else a readable form with a digest, so two values never share a
/// branch.
fn branch_part(value: &str) -> String {
    if !value.is_empty()
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return value.to_string();
    }
    state::path_component(value)
}

#[allow(clippy::too_many_arguments)]
fn new_record(
    workspace: &Path,
    id: &str,
    key: &str,
    spec: &LoopSpec,
    digest: String,
    (definition_revision, head): (&str, &str),
    inputs: Value,
    branch_keyed: bool,
) -> Result<RunRecord> {
    let base_branch = match &spec.base_branch {
        Some(branch) => branch.clone(),
        None => git::default_branch(workspace),
    };
    let base_commit = git::resolve_branch(workspace, &base_branch)?;
    let base = git::merge_base(workspace, head, &base_commit)?;
    let start_is_candidate = git::holds_run_commits(workspace, &base, head)?;
    let run_id = uuid::Uuid::now_v7().to_string();
    let branch = if branch_keyed {
        key.to_string()
    } else {
        let loop_path = id.split('/').map(branch_part).collect::<Vec<_>>().join("/");
        format!("struo/{loop_path}/{}", branch_part(key))
    };
    let mut record = RunRecord {
        schema: RUN_SCHEMA.to_string(),
        id: run_id,
        loop_target: id.to_string(),
        key: key.to_string(),
        definition_digest: digest,
        definition_revision: definition_revision.to_string(),
        inputs,
        base_branch,
        base,
        branch,
        start: head.to_string(),
        start_is_candidate,
        latest: head.to_string(),
        status: RunStatus::Running,
        reason: None,
        position: 0,
        retries: 0,
        attempts: BTreeMap::new(),
        results: BTreeMap::new(),
        step_order: spec
            .steps
            .iter()
            .chain(&spec.on_failure)
            .map(|step| step.name().to_string())
            .collect(),
        // An edit that puts the code back where the run started makes no
        // progress either.
        produced_trees: vec![git::tree(workspace, head)?],
        reasons: Vec::new(),
        calls: Vec::new(),
        answers: BTreeMap::new(),
        answer_seen: BTreeMap::new(),
        approvals: Vec::new(),
        grants: BTreeMap::new(),
        guard_commits: BTreeMap::new(),
        grant_requests: BTreeMap::new(),
        server: false,
        approved_at: None,
        access: Vec::new(),
        access_dropped: 0,
        history: Vec::new(),
        created_at_unix_ms: now_ms(),
        updated_at_unix_ms: now_ms(),
    };
    record.note(
        "admitted",
        json!({"revision": head, "candidate": start_is_candidate}),
    );
    Ok(record)
}

/// Deletes a finished run's scratch files and cache store; its record,
/// access log, and commits stay.
fn cleanup(store: &RunStore, record: &RunRecord) {
    let scratch = store.scratch(&record.id);
    let _ = std::fs::remove_dir_all(&scratch);
}

/// What `struo run` reports about a run.
fn report(record: &RunRecord) -> Value {
    let ordered = record
        .step_order
        .iter()
        .filter_map(|name| record.results.get(name));
    let rest = record
        .results
        .values()
        .filter(|result| !record.step_order.contains(&result.step));
    let steps = ordered
        .chain(rest)
        .map(|result| {
            json!({
                "step": result.step,
                "status": result.status,
                "revision": result.revision,
                "attempt": result.attempt,
                "cache": result.cache,
                "detail": result.detail,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "schema": "struo.loop_report.v1",
        "run": record.id,
        "loop": record.loop_target,
        "key": record.key,
        "status": record.status,
        "reason": record.reason,
        "latest": record.latest,
        "branch": record.branch,
        "retries": record.retries,
        "steps": steps,
        "question": function::question(record),
    })
}

pub(crate) fn render_report(value: &Value) -> String {
    let mut text = format!(
        "loop {} ({}) {}: {}\n",
        value["loop"].as_str().unwrap_or_default(),
        value["key"].as_str().unwrap_or_default(),
        value["status"].as_str().unwrap_or_default(),
        value["reason"].as_str().unwrap_or("")
    );
    let _ = writeln!(
        text,
        "  latest {}  retries {}",
        value["latest"].as_str().unwrap_or_default(),
        value["retries"]
    );
    if let Some(hint) = value["hint"].as_str() {
        let _ = writeln!(text, "  {hint}");
    }
    for step in value["steps"].as_array().into_iter().flatten() {
        let cache = match (
            step["cache"]["hits"].as_u64(),
            step["cache"]["total"].as_u64(),
        ) {
            (Some(hits), Some(total)) => format!("  {hits}/{total} from cache"),
            _ => String::new(),
        };
        let _ = writeln!(
            text,
            "  {:<24} {}{cache}",
            step["step"].as_str().unwrap_or_default(),
            step["status"].as_str().unwrap_or_default()
        );
    }
    // A person decides on what the question sees, so they read it here.
    for (name, seen) in value["question"]["sees"].as_object().into_iter().flatten() {
        let _ = writeln!(text, "\n{name}:\n{:#}", seen["output"]);
    }
    text
}

/// Records a person's answer to an `ask_person` step of a waiting run.
pub(crate) fn answer(
    workspace: &Path,
    id: &str,
    inputs: &Value,
    step: &str,
    answer: Value,
) -> Result<Value> {
    let (target, spec) =
        find_loop(workspace, id)?.with_context(|| format!("`{id}` is not a loop target"))?;
    let (key, _) = run_key(workspace, &spec, inputs)?;
    let is_function = spec.run.is_some();
    if !is_function
        && !matches!(
            spec.step(step),
            Some((_, struo_frontend::loops::Step::AskPerson { .. }))
        )
    {
        bail!(
            "loop `{}` has no `ask_person` step named `{step}`",
            target.label.id
        );
    }
    let store = RunStore::new(workspace);
    let mut lock = store.lock(&target.label.id, &key)?;
    let _guard = lock
        .try_write()
        .context("another process is advancing this run")?;
    let mut record = store.load(&target.label.id, &key)?.with_context(|| {
        format!(
            "loop `{}` has no run for `{key}`; start it with `struo run {}`",
            target.label.id, target.label.id
        )
    })?;
    if is_function {
        function::check_answer(&record, step, &answer)?;
    }
    record.answers.insert(step.to_string(), answer);
    record.answer_seen.remove(step);
    record.note("answered", json!({"step": step, "by": whoami()}));
    store.save(&mut record)?;
    Ok(
        json!({"run": record.id, "answered": step, "next": format!("struo run {}{}", shell_word(&target.label.id), input_hint(&spec, &record))}),
    )
}

/// Moves a run's base to the current merge base with its base branch.
pub(crate) fn rebase(workspace: &Path, id: &str, inputs: &Value) -> Result<Value> {
    let (target, spec) =
        find_loop(workspace, id)?.with_context(|| format!("`{id}` is not a loop target"))?;
    let (key, _) = run_key(workspace, &spec, inputs)?;
    let store = RunStore::new(workspace);
    let mut lock = store.lock(&target.label.id, &key)?;
    let _guard = lock
        .try_write()
        .context("another process is advancing this run")?;
    let mut record = store
        .load(&target.label.id, &key)?
        .with_context(|| format!("loop `{}` has no run for `{key}`", target.label.id))?;
    let base_commit = git::resolve_branch(workspace, &record.base_branch)?;
    let base = git::merge_base(workspace, &record.latest, &base_commit)?;
    record.note("rebased", json!({"from": record.base, "to": base}));
    record.base.clone_from(&base);
    store.save(&mut record)?;
    Ok(json!({"run": record.id, "base": base}))
}

/// Records a person's grant for a local run, at an interactive terminal, after
/// showing them what the grant allows.
pub(crate) fn grant(workspace: &Path, id: &str, inputs: &Value, name: &str) -> Result<Value> {
    use std::io::{BufRead as _, IsTerminal as _, Write as _};
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        bail!("`struo loop grant` needs an interactive terminal, so no script or agent can grant for a person");
    }
    let (target, spec) =
        find_loop(workspace, id)?.with_context(|| format!("`{id}` is not a loop target"))?;
    let (key, _) = run_key(workspace, &spec, inputs)?;
    let store = RunStore::new(workspace);
    let mut lock = store.lock(&target.label.id, &key)?;
    let _guard = lock
        .try_write()
        .context("another process is advancing this run")?;
    let mut record = store.load(&target.label.id, &key)?.with_context(|| {
        format!(
            "loop `{}` has no run for `{key}`; start it with `struo run {}`",
            target.label.id, target.label.id
        )
    })?;
    if let Some(pending) = record.grant_requests.get(name) {
        let mut stderr = std::io::stderr();
        writeln!(
            stderr,
            "The grant `{name}` lets run {} do this:\n{}\nType `grant` to allow it: ",
            record.id,
            serde_json::to_string_pretty(&pending.request["steps"])?
        )?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        if line.trim() != "grant" {
            bail!("not granted");
        }
    }
    let pending = grants::grant_locally(&mut record, name, &whoami())?;
    store.save(&mut record)?;
    Ok(json!({
        "run": record.id,
        "granted": name,
        "digest": pending.digest,
        "next": format!("struo run {}{}", shell_word(&target.label.id), input_hint(&spec, &record)),
    }))
}

fn whoami() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".to_string())
}

/// Runs, newest first.
pub(crate) fn runs(workspace: &Path, loop_target: Option<&str>, limit: usize) -> Result<Value> {
    let store = RunStore::new(workspace);
    let runs = store.list(loop_target.map(|id| id.trim_start_matches("//")), limit)?;
    Ok(json!({
        "schema": "struo.loop_runs.v1",
        "runs": runs.iter().map(report).collect::<Vec<_>>(),
    }))
}

/// A run's access records: secret reads and proxied requests, optionally
/// for one step.
pub(crate) fn audit(workspace: &Path, run: &str, step: Option<&str>) -> Result<Value> {
    let record = RunStore::new(workspace).find(run)?;
    let records = record
        .access
        .iter()
        .filter(|access| {
            step.is_none_or(|step| {
                // Secret reads name their step in `subject`, proxied requests in
                // `attribution`.
                let record = &access.record;
                record["subject"]["step"] == step || record["attribution"]["step"] == step
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "schema": "struo.loop_audit.v1",
        "run": record.id,
        "loop": record.loop_target,
        "dropped": record.access_dropped,
        "records": records,
    }))
}
