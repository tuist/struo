//! `struo exec` - execute a literal action through the cache.
//!
//! Low-level action surface for direct commands, ad-hoc shell-outs, and
//! script adapters. With `--script`, or when argv names a runtime, script,
//! and optional args and the file carries `struo` headers, Struo treats argv
//! as a script execution request.
//!
//! Stdout always carries the wrapped program's stdout verbatim
//! (transparency), regardless of `--format`. Stderr carries the
//! wrapped program's stderr plus a Struo trailer; the trailer's
//! shape is human-readable by default and structured under `json` or
//! `toon`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Serialize;
use struo_cas::{ActionResult, CacheProvider, Digest};
use struo_core::{
    tool_env, workspace_tool_command, workspace_tool_env, Action, CacheState, EvidenceCacheState,
    EvidenceSubject, Executor, InputDigestBuilder, KeyedSources, NetworkPolicy, OutputSymlinkMode,
    RemoteExecution, ResourceLimits, ResourceRequest, RunEventBus, RunOpts, SandboxMode,
    WorkspacePath, Xdg,
};
use struo_frontend::{parse_script_annotations, ScriptAnnotations};
use tokio::io::AsyncWriteExt;

use crate::cli::{exit_from, Format, Output};
use crate::commands::util::{
    capture_tokio_command_output, relative_path, write_cache_blob, CapturedOutput,
    CHILD_OUTPUT_LIMIT,
};
use crate::render;

mod verification;

const MAX_SCRIPT_GLOB_MATCHES: usize = 1_000;

const SCRIPT_EXEC_USAGE: &str = "`struo exec --script` expects `<runtime> <script> [args...]`";

#[derive(Serialize)]
struct ExecTrailer<'a> {
    action_digest: String,
    cache: &'a str,
    exit_code: i32,
}

/// Inputs to [`exec`], grouped so the function signature stays
/// readable as the verb gains options. Owned types: the call site
/// builds these from the command-line parser and hands them over.
#[allow(
    clippy::struct_excessive_bools,
    reason = "the command-line flags model independent operation settings"
)]
#[derive(Clone)]
pub struct ExecArgs {
    pub sandbox: SandboxMode,
    pub script: bool,
    pub env: Vec<(String, String)>,
    pub cwd: Option<WorkspacePath>,
    pub timeout_ms: Option<u64>,
    pub cache_failures: bool,
    pub resource_limits: ResourceLimits,
    pub remote: Option<RemoteExecution>,
    pub network: NetworkPolicy,
    pub argv: Vec<String>,
    /// Run the action twice while bypassing the cache and report whether the
    /// two trials produced identical results, instead of executing normally.
    pub verify_reproducible: bool,
}

#[derive(Clone)]
struct ScriptInvocation {
    workspace: PathBuf,
    runtime: String,
    runtime_args: Vec<String>,
    script_path: WorkspacePath,
    script_args: Vec<String>,
    needs: Vec<WorkspacePath>,
    tools: Vec<(String, String)>,
    uses: Vec<String>,
    uncached: bool,
    fingerprints: Vec<String>,
    inputs: Vec<WorkspacePath>,
    cwd: WorkspacePath,
    env: BTreeMap<String, String>,
    outputs: Vec<WorkspacePath>,
    output_symlink_mode: OutputSymlinkMode,
    timeout_ms: Option<u64>,
    remote: Option<RemoteExecution>,
    sandbox: SandboxMode,
    network: NetworkPolicy,
}

#[derive(Clone)]
struct ScriptGraphOptions<'a> {
    explicit_env: BTreeMap<String, String>,
    timeout_ms_override: Option<u64>,
    remote_override: Option<RemoteExecution>,
    sandbox: SandboxMode,
    network: NetworkPolicy,
    resource_limits: ResourceLimits,
    xdg: Option<&'a Xdg>,
}

enum ExecPlan<'a> {
    Command(Action),
    Script(Box<ScriptInvocation>, ScriptGraphOptions<'a>),
}

impl ExecPlan<'_> {
    async fn prepare(
        self,
        cache: &CacheProvider,
        opts: RunOpts,
        bus: Option<&RunEventBus>,
    ) -> Result<(Action, bool, KeyedSources)> {
        match self {
            Self::Command(action) => Ok((action, false, Vec::new())),
            Self::Script(invocation, options) => {
                script_action_with_dependency_graph(cache, opts, *invocation, options, bus).await
            }
        }
    }
}

#[derive(Clone)]
struct DependencyFingerprint {
    script_path: String,
    digest: Digest,
    outputs: Vec<WorkspacePath>,
}

#[derive(Debug)]
struct FingerprintResult {
    command: String,
    digest: Digest,
}

struct FingerprintShell {
    program: String,
    command_arg: &'static str,
}

pub async fn exec(
    workspace: &Path,
    xdg: &Xdg,
    cache: &CacheProvider,
    args: ExecArgs,
    output: Output,
) -> Result<ExitCode> {
    if args.verify_reproducible {
        return verification::exec(workspace, xdg, args, output).await;
    }
    let opts = RunOpts {
        cache_failures: args.cache_failures,
    };
    let resource_limits = args.resource_limits.clone();
    let program = args.argv.first().cloned().unwrap_or_default();
    let (workspace, plan) = plan_exec_action(workspace, xdg, args).await?;

    // Live run reporter. Build and test runs stream through the same
    // reporter via `commands::graph::mod.rs`; exec runs join the stream
    // too so the Tuist dashboard carries a complete picture of what
    // actually ran in a workspace, not only its typed-graph work.
    // Opening the bus before execution publishes `RunStarted` before
    // the first action lifecycle event.
    let bus = RunEventBus::new(EVENT_BUS_CAPACITY);
    let live_reporter = crate::live_run_reporter::spawn(
        &bus,
        &workspace,
        struo_core::Xdg::from_env(),
        crate::cache_provider::account(&workspace),
        crate::cache_provider::project(&workspace),
        output,
    )
    .await;
    let run_started_epoch_ms = crate::bus_events::now_ms();
    crate::bus_events::run_started(&bus, EXEC_TARGET_ID, run_started_epoch_ms);

    // Perform the body of the exec, capturing its exit code so we can
    // emit `run_completed` and drain the reporter on success or failure.
    let body_result = async {
        let (action, uncached, sources) = plan.prepare(cache, opts, Some(&bus)).await?;
        exec_body(
            &bus,
            cache,
            &workspace,
            opts,
            resource_limits,
            &action,
            uncached,
            sources,
            output,
        )
        .await
    }
    .await;

    // Always finalize. On error we don't know the exit code the user
    // process would have returned; `-1` is the convention the server
    // projector already handles for "unknown" (see the sentinel in
    // `projector.ex` for aborted actions).
    let finalize_exit_code = match &body_result {
        Ok(outcome) => outcome.exit_code(),
        Err(_) => -1,
    };
    crate::bus_events::run_completed(&bus, finalize_exit_code);
    live_reporter.finish().await;

    body_result
        .map(ExecOutcome::into_exit_code)
        .map_err(|error| explain_unstartable_script(&workspace, &program, error))
}

/// A script passed without its interpreter fails to start with a bare
/// operating system error, so name the command that runs it.
fn explain_unstartable_script(
    workspace: &Path,
    program: &str,
    error: anyhow::Error,
) -> anyhow::Error {
    let failed_to_start = error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<struo_core::Error>(),
            Some(struo_core::Error::Spawn { .. })
        )
    });
    let is_script = || resolve_script_abs(workspace, program).is_ok_and(|path| path.is_file());
    if !failed_to_start || !is_script() {
        return error;
    }
    anyhow::anyhow!(
        "`{program}` cannot start on its own. Name the interpreter that runs it, \
         such as `struo exec -- bash {program}`"
    )
}

struct ExecOutcome {
    exit_code: i32,
}

impl ExecOutcome {
    fn exit_code(&self) -> i32 {
        self.exit_code
    }

    fn into_exit_code(self) -> ExitCode {
        exit_from(self.exit_code)
    }
}

/// Normal (non-verify) exec body. Runs the action, emits its
/// `ActionCompleted`, and completes the sound + evidence + output
/// side-effects. `run_completed` and reporter drain happen in the
/// caller so both the success and the error path finalize uniformly.
#[allow(clippy::too_many_arguments)]
async fn exec_body(
    bus: &RunEventBus,
    cache: &CacheProvider,
    workspace: &Path,
    opts: RunOpts,
    resource_limits: ResourceLimits,
    action: &Action,
    uncached: bool,
    sources: KeyedSources,
    output: Output,
) -> Result<ExecOutcome> {
    let streams_live = action_remote(action).is_some() && output.format == Format::Human;
    let action_started_at = Instant::now();
    let action_started_epoch_ms = crate::bus_events::now_ms();
    let outcome = run_exec_action(
        cache,
        workspace,
        opts,
        resource_limits,
        action,
        streams_live,
        uncached,
        sources,
    )
    .await?;
    let action_duration_ms = u64::try_from(action_started_at.elapsed().as_millis()).unwrap_or(0);
    crate::bus_events::action_completed(
        bus,
        EXEC_TARGET_ID,
        EXEC_VERB,
        0,
        None,
        None,
        &[],
        None,
        None,
        action_duration_ms,
        outcome.cache == CacheState::Hit,
        outcome.result.exit_code,
        action_started_epoch_ms,
        EXEC_WORKER_ID,
        0,
        i64::try_from(action_duration_ms).unwrap_or(i64::MAX),
        &outcome.action.to_string(),
        1,
    );
    crate::sound::emit(sound_for_action_outcome(&outcome));
    crate::sound::emit(if outcome.result.exit_code == 0 {
        crate::sound::Event::Finished
    } else {
        crate::sound::Event::Failed
    });
    let cache_state = if uncached {
        EvidenceCacheState::Bypass
    } else {
        outcome.cache.into()
    };
    crate::commands::evidence::record_action_result(
        workspace,
        EvidenceSubject::command(outcome.action),
        outcome.action,
        action.input_digest(),
        None,
        cache_state,
        &outcome.result,
    )
    .await;
    write_exec_output(cache, output, streams_live, &outcome, cache_state).await?;
    if output.format == Format::Human {
        if let Some(hint) =
            struo_engine::analysis::missing_program_hint(action, outcome.result.exit_code)
        {
            eprintln!("struo: {hint}");
        }
    }
    Ok(ExecOutcome {
        exit_code: outcome.result.exit_code,
    })
}

// Synthetic target id for exec runs. The server's projector treats
// run and action identifiers as opaque strings; a stable label here
// keeps every exec run groupable in the dashboard the way one typed
// target groups its actions during a build. We never emit multiple
// exec actions under the same bus, so a static string is enough.
const EXEC_TARGET_ID: &str = "exec";

// Server-side projector normalizes unknown capabilities to "build"
// (see `defp project_action/… capability` in the Elixir projector).
// Passing an explicit "exec" lets us tag these rows distinctly in a
// future projector pass without needing a client release first.
const EXEC_VERB: &str = "exec";

// Exec runs one action at a time, so there is only one worker lane.
const EXEC_WORKER_ID: &str = "exec";

const EVENT_BUS_CAPACITY: usize = 1024;

async fn plan_exec_action<'a>(
    workspace: &Path,
    xdg: &'a Xdg,
    args: ExecArgs,
) -> Result<(PathBuf, ExecPlan<'a>)> {
    let ExecArgs {
        sandbox,
        network,
        script,
        env,
        cwd,
        timeout_ms,
        cache_failures: _,
        resource_limits,
        remote,
        argv,
        verify_reproducible: _,
    } = args;
    let explicit_env = env.into_iter().collect::<BTreeMap<_, _>>();
    if script || is_annotated_script(workspace, &argv)? {
        let mut invocation = script_invocation(
            workspace,
            explicit_env.clone(),
            cwd,
            timeout_ms,
            remote,
            sandbox,
            Some(xdg),
            &argv,
        )
        .await?;
        invocation.network = network;
        let options = ScriptGraphOptions {
            explicit_env,
            timeout_ms_override: timeout_ms,
            remote_override: invocation.remote.clone(),
            sandbox,
            network,
            resource_limits,
            xdg: Some(xdg),
        };
        Ok((
            invocation.workspace.clone(),
            ExecPlan::Script(Box::new(invocation), options),
        ))
    } else {
        Ok((
            workspace.to_path_buf(),
            ExecPlan::Command(Action::RunCommand {
                argv,
                env: explicit_env,
                cwd,
                input_digest: None,
                inputs: vec![],
                outputs: vec![],
                stdout_path: None,
                stderr_path: None,
                output_symlink_mode: OutputSymlinkMode::default(),
                resources: ResourceRequest::default(),
                sandbox,
                network,
                timeout_ms,
                success_exit_codes: vec![0],
                remote: match remote {
                    Some(binding) => Some(Box::new(
                        crate::cache_provider::resolve_execution_image(workspace, xdg, binding)
                            .await?,
                    )),
                    None => None,
                },
                toolchain_guard: None,
            }),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_exec_action(
    cache: &CacheProvider,
    workspace: &Path,
    opts: RunOpts,
    resource_limits: ResourceLimits,
    action: &Action,
    streams_live: bool,
    uncached: bool,
    sources: KeyedSources,
) -> Result<struo_core::Outcome> {
    let runner = struo_core::Runner::with_cache(cache.clone(), workspace, opts)
        .with_resource_limits(resource_limits)
        .with_keyed_sources(sources);
    let outcome = if uncached {
        fresh_outcome(&runner, action, streams_live).await?
    } else if streams_live {
        runner
            .run_streaming(action)
            .await
            .context("executing action")?
    } else {
        runner.run(action).await.context("executing action")?
    };
    Ok(outcome)
}

async fn fresh_outcome(
    runner: &struo_core::Runner,
    action: &Action,
    stream: bool,
) -> Result<struo_core::Outcome> {
    Ok(struo_core::Outcome {
        action: action.digest(),
        result: runner.run_fresh(action, stream).await?,
        cache: CacheState::Miss,
    })
}

async fn write_exec_output(
    cache: &CacheProvider,
    output: Output,
    streams_live: bool,
    outcome: &struo_core::Outcome,
    cache_state: EvidenceCacheState,
) -> Result<()> {
    // tokio::io::stdout/stderr are line-buffered. Flush explicitly so
    // the bytes reach the pipe before the process exits; without this,
    // captured output is empty under timing pressure (we observed this
    // as flaky shellspec failures on macOS CI).
    let mut out = tokio::io::stdout();
    let streamed_now = streams_live && outcome.cache == CacheState::Miss;
    if !streamed_now {
        if let Some(digest) = outcome.result.stdout {
            write_cache_blob(cache, &digest, &mut out).await?;
        }
    }
    // Flush explicitly so the wrapped stdout is visible before the
    // Struo stderr trailer, even under macOS CI timing pressure.
    out.flush().await?;
    let mut err = tokio::io::stderr();
    if !streamed_now {
        if let Some(digest) = outcome.result.stderr {
            write_cache_blob(cache, &digest, &mut err).await?;
        }
    }

    let tag = cache_state.as_str();
    let trailer = ExecTrailer {
        action_digest: outcome.action.to_string(),
        cache: tag,
        exit_code: outcome.result.exit_code,
    };
    let trailer = match output.format {
        Format::Human => {
            if output.quiet {
                String::new()
            } else {
                format!(
                    "struo: cache {tag} action={} exit={}\n",
                    outcome.action, outcome.result.exit_code
                )
            }
        }
        Format::Json | Format::Toon => render::structured(output.format, &trailer)?,
    };
    if !trailer.is_empty() {
        err.write_all(trailer.as_bytes()).await?;
    }
    err.flush().await?;
    Ok(())
}

#[cfg(test)]
async fn script_action(
    workspace: &Path,
    explicit_env: Vec<(String, String)>,
    cwd_override: Option<WorkspacePath>,
    timeout_ms_override: Option<u64>,
    remote_override: Option<RemoteExecution>,
    argv: &[String],
) -> Result<(PathBuf, Action)> {
    let invocation = script_invocation(
        workspace,
        explicit_env.into_iter().collect(),
        cwd_override,
        timeout_ms_override,
        remote_override,
        SandboxMode::Off,
        None,
        argv,
    )
    .await?;
    let (input_digest, _) =
        script_input_digest(&invocation.workspace, &invocation.inputs, &[], &[])?;
    let action = action_from_script_invocation(&invocation, Some(input_digest), &[]).await?;
    Ok((invocation.workspace.clone(), action))
}

async fn action_from_script_invocation(
    invocation: &ScriptInvocation,
    input_digest: Option<Digest>,
    dependencies: &[DependencyFingerprint],
) -> Result<Action> {
    let mut argv = if !invocation.uses.is_empty() && !invocation.runtime.contains('/') {
        vec![format!("/bin/{}", invocation.runtime)]
    } else if !invocation.tools.is_empty()
        || !invocation.uses.is_empty()
        || uses_provider_environment(invocation.remote.as_ref())?
    {
        vec![invocation.runtime.clone()]
    } else {
        resolve_runtime(&invocation.workspace, &invocation.runtime).await?
    };
    argv.extend(invocation.runtime_args.clone());
    argv.push(host_script_path(
        invocation.script_path.as_str(),
        Some(&invocation.cwd),
    )?);
    argv.extend(invocation.script_args.clone());

    let mut inputs = invocation.inputs.clone();
    inputs.extend(
        dependencies
            .iter()
            .flat_map(|dependency| dependency.outputs.iter().cloned()),
    );
    inputs.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    inputs.dedup();

    Ok(Action::RunCommand {
        argv,
        env: invocation.env.clone(),
        cwd: Some(invocation.cwd.clone()),
        input_digest,
        inputs,
        outputs: invocation.outputs.clone(),
        stdout_path: None,
        stderr_path: None,
        output_symlink_mode: invocation.output_symlink_mode,
        resources: ResourceRequest::default(),
        sandbox: invocation.sandbox,
        network: invocation.network,
        timeout_ms: invocation.timeout_ms,
        success_exit_codes: vec![0],
        remote: invocation.remote.clone().map(Box::new),
        toolchain_guard: None,
    })
}

fn remote_execution(provider: Option<&str>) -> Option<RemoteExecution> {
    provider.map(RemoteExecution::provider)
}

fn uses_provider_environment(binding: Option<&RemoteExecution>) -> Result<bool> {
    Ok(binding
        .map(Executor::from_binding)
        .transpose()?
        .is_some_and(|executor| executor != Executor::Local))
}

fn resolve_script_remote(
    workspace: &Path,
    xdg: Option<&Xdg>,
    remote_override: Option<RemoteExecution>,
    annotation_provider: Option<&str>,
) -> Result<Option<RemoteExecution>> {
    if remote_override.is_some() {
        return Ok(remote_override);
    }
    let Some(provider) = annotation_provider else {
        return Ok(None);
    };
    match xdg {
        Some(xdg) => crate::cache_provider::resolve_execution(workspace, xdg, Some(provider))
            .map(Some)
            .with_context(|| format!("resolving remote execution provider `{provider}`")),
        None => Ok(remote_execution(Some(provider))),
    }
}

fn action_remote(action: &Action) -> Option<&RemoteExecution> {
    match action {
        Action::RunCommand { remote, .. } => remote.as_deref(),
        _ => None,
    }
}

fn sound_for_action_outcome(outcome: &struo_core::Outcome) -> crate::sound::Event {
    if outcome.result.exit_code != 0 {
        crate::sound::Event::ActionFailed
    } else if outcome.cache == CacheState::Hit {
        crate::sound::Event::ActionCacheHit
    } else {
        crate::sound::Event::ActionExecuted
    }
}

fn is_annotated_script(workspace: &Path, argv: &[String]) -> Result<bool> {
    let Ok((_, _, script_arg, _)) = parse_script_exec_argv(workspace, argv) else {
        return Ok(false);
    };
    let Ok(script_abs) = resolve_script_abs(workspace, script_arg) else {
        return Ok(false);
    };
    let annotations = match parse_script_annotations(&script_abs, script_arg) {
        Ok(annotations) => annotations,
        Err(error) if struo_frontend::script_has_struo_directives(&script_abs)? => {
            return Err(error.into());
        }
        Err(_) => return Ok(false),
    };
    Ok(has_struo_annotations(&annotations))
}

async fn script_action_with_dependency_graph(
    cache: &CacheProvider,
    opts: RunOpts,
    invocation: ScriptInvocation,
    graph_options: ScriptGraphOptions<'_>,
    bus: Option<&RunEventBus>,
) -> Result<(Action, bool, KeyedSources)> {
    let root_id = invocation.script_path.as_str().to_string();
    let mut graph = collect_script_graph(invocation, &graph_options).await?;
    provision_script_tools(cache, &graph_options, &mut graph, bus).await?;
    let root = graph
        .get(&root_id)
        .with_context(|| format!("script graph root `{root_id}` was not collected"))?;
    let dependency_fingerprints = run_script_graph_dependencies(
        cache,
        opts,
        &graph,
        root_id.as_str(),
        graph_options.resource_limits,
    )
    .await?;
    let fingerprints = run_fingerprint_commands(root).await?;
    let (input_digest, sources) = script_input_digest(
        &root.workspace,
        &root.inputs,
        &dependency_fingerprints,
        &fingerprints,
    )?;
    let action =
        action_from_script_invocation(root, Some(input_digest), &dependency_fingerprints).await?;
    Ok((action, root.uncached, sources))
}

fn script_tool_groups(
    graph: &mut BTreeMap<String, ScriptInvocation>,
) -> Result<Vec<Vec<&mut ScriptInvocation>>> {
    let mut groups: Vec<Vec<&mut ScriptInvocation>> = Vec::new();
    for (script, invocation) in graph
        .iter_mut()
        .filter(|(_, script)| !script.tools.is_empty() || !script.uses.is_empty())
    {
        for (name, _) in &invocation.tools {
            anyhow::ensure!(
                !invocation.env.contains_key(name),
                "script `{script}`: tool binding cannot replace `{name}`"
            );
        }
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group[0].remote == invocation.remote)
        {
            group.push(invocation);
        } else {
            groups.push(vec![invocation]);
        }
    }
    Ok(groups)
}

async fn provision_script_tools(
    cache: &CacheProvider,
    options: &ScriptGraphOptions<'_>,
    graph: &mut BTreeMap<String, ScriptInvocation>,
    bus: Option<&RunEventBus>,
) -> Result<()> {
    let groups = script_tool_groups(graph)?;
    if groups.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(
        !options.network.is_denied(),
        "script graph tool provisioning cannot enforce --network deny"
    );
    // Each build session owns its resource pool, so placements share the budget in turn.
    for group in groups {
        let targets = group
            .iter()
            .flat_map(|script| script.tools.iter().map(|(_, target)| target.clone()))
            .collect::<BTreeSet<_>>();
        let paths = super::graph::build_script_tools(
            &group[0].workspace,
            cache,
            options.sandbox,
            options.resource_limits.clone(),
            targets,
            group
                .iter()
                .filter(|s| !s.uses.is_empty())
                .map(|s| (s.script_path.as_str(), s.uses.as_slice()))
                .collect(),
            group[0].remote.clone(),
            bus,
        )
        .await?;
        for invocation in group {
            let mut runtimes = BTreeMap::new();
            if !uses_provider_environment(invocation.remote.as_ref())? {
                anyhow::ensure!(
                    invocation.sandbox != SandboxMode::ReadOnlyWorkspace,
                    "script tools require input staging"
                );
                invocation.sandbox = SandboxMode::CopiedInputs;
            }
            let mut files =
                struo_core::tool_runtime_files(&invocation.runtime, invocation.remote.as_ref())?;
            if !invocation.uses.is_empty() && !files.is_empty() {
                files.extend(struo_core::program_libraries());
            }
            for path in files {
                let digest = struo_core::file_sha256_hex(Path::new(&path))?;
                runtimes.insert(path, digest);
            }
            let search_path = if invocation.uses.is_empty() {
                "/nonexistent".to_owned()
            } else {
                let root = paths
                    .get(invocation.script_path.as_str())
                    .context("script environment did not build")?;
                invocation.inputs.push(root.clone());
                format!(
                    "{}/{}/bin",
                    struo_core::EXECUTION_ROOT_MARKER,
                    root.as_str()
                )
            };
            invocation.env.insert("PATH".into(), search_path);
            // Image-bound workers already isolate the inputs and key the runtime.
            // Explicit artifact bindings still require the closed tool sandbox.
            if !invocation.tools.is_empty()
                || !runtimes.is_empty()
                || invocation
                    .remote
                    .as_ref()
                    .and_then(|r| r.environment.as_ref())
                    .is_none()
            {
                invocation.env.insert(
                    struo_core::TOOL_SANDBOX_POLICY.into(),
                    serde_json::to_string(&runtimes)?,
                );
            }
            for (name, target) in &invocation.tools {
                let path = paths
                    .get(target)
                    .with_context(|| format!("script tool `{target}` did not build"))?;
                invocation.env.insert(
                    name.to_owned(),
                    relative_path(invocation.cwd.as_str(), path.as_str()),
                );
                invocation.inputs.push(path.clone());
            }
            invocation.inputs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
            invocation.inputs.dedup();
        }
    }
    Ok(())
}

async fn collect_script_graph(
    root: ScriptInvocation,
    graph_options: &ScriptGraphOptions<'_>,
) -> Result<BTreeMap<String, ScriptInvocation>> {
    let mut graph = BTreeMap::new();
    let mut stack = Vec::new();
    collect_script_node(root, graph_options, &mut graph, &mut stack).await?;
    Ok(graph)
}

fn collect_script_node<'a>(
    invocation: ScriptInvocation,
    graph_options: &'a ScriptGraphOptions<'a>,
    graph: &'a mut BTreeMap<String, ScriptInvocation>,
    stack: &'a mut Vec<String>,
) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
    Box::pin(async move {
        let id = invocation.script_path.as_str().to_string();
        if let Some(position) = stack.iter().position(|candidate| candidate == &id) {
            let mut cycle = stack[position..].to_vec();
            cycle.push(id);
            anyhow::bail!("script dependency cycle: {}", cycle.join(" -> "));
        }
        if graph.contains_key(&id) {
            return Ok(());
        }

        stack.push(id.clone());
        for need in invocation.needs.clone() {
            let path = need.resolve(&invocation.workspace);
            if !path.exists() {
                anyhow::bail!(
                    "script `{id}` needs `{need}`, which does not exist: {}. \
                     Paths in `# struo needs` are relative to the script's own directory",
                    path.display()
                );
            }
            let dependency =
                dependency_script_invocation(&invocation.workspace, graph_options, &need).await?;
            collect_script_node(dependency, graph_options, graph, stack).await?;
        }
        stack.pop();
        graph.insert(id, invocation);
        Ok(())
    })
}

async fn dependency_script_invocation(
    workspace: &Path,
    graph_options: &ScriptGraphOptions<'_>,
    script_path: &WorkspacePath,
) -> Result<ScriptInvocation> {
    let script_arg = script_path.as_str();
    let script_abs = resolve_script_abs(workspace, script_arg)?;
    let annotations = parse_script_annotations(&script_abs, script_arg)
        .with_context(|| format!("parsing struo headers for dependency `{script_arg}`"))?;
    let mut invocation = script_invocation_from_annotations(
        workspace,
        &script_abs,
        annotations,
        None,
        Vec::new(),
        graph_options.explicit_env.clone(),
        None,
        graph_options.timeout_ms_override,
        graph_options.remote_override.clone(),
        graph_options.sandbox,
        graph_options.xdg,
    )
    .await?;
    invocation.network = graph_options.network;
    Ok(invocation)
}

async fn run_script_graph_dependencies(
    cache: &CacheProvider,
    opts: RunOpts,
    graph: &BTreeMap<String, ScriptInvocation>,
    root_id: &str,
    resource_limits: ResourceLimits,
) -> Result<Vec<DependencyFingerprint>> {
    let target_count = graph.len().saturating_sub(1);
    let mut completed = BTreeSet::new();
    let mut fingerprints: BTreeMap<String, DependencyFingerprint> = BTreeMap::new();
    let root = graph
        .get(root_id)
        .with_context(|| format!("script graph root `{root_id}` vanished from the graph"))?;
    let runner = struo_core::Runner::with_cache(cache.clone(), root.workspace.clone(), opts)
        .with_resource_limits(resource_limits);

    while completed.len() < target_count {
        let ready = graph
            .iter()
            .filter(|(id, invocation)| {
                id.as_str() != root_id
                    && !completed.contains(id.as_str())
                    && invocation
                        .needs
                        .iter()
                        .all(|need| completed.contains(need.as_str()))
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        if ready.is_empty() {
            anyhow::bail!("cycle detected while running script graph rooted at `{root_id}`");
        }

        let mut tasks = tokio::task::JoinSet::new();
        for id in ready {
            let invocation = graph
                .get(&id)
                .with_context(|| format!("script dependency `{id}` vanished from the graph"))?
                .clone();
            let dependency_fingerprints = dependency_fingerprints_for(&invocation, &fingerprints)?;
            let runner = runner.clone();
            tasks.spawn(async move {
                run_dependency_script(runner, invocation, dependency_fingerprints)
                    .await
                    .map(|fingerprint| (id, fingerprint))
            });
        }

        while let Some(joined) = tasks.join_next().await {
            let (id, fingerprint) = joined.context("joining script dependency task")??;
            completed.insert(id.clone());
            fingerprints.insert(id, fingerprint);
        }
    }

    dependency_fingerprints_for(root, &fingerprints)
}

fn dependency_fingerprints_for(
    invocation: &ScriptInvocation,
    fingerprints: &BTreeMap<String, DependencyFingerprint>,
) -> Result<Vec<DependencyFingerprint>> {
    invocation
        .needs
        .iter()
        .map(|need| {
            fingerprints
                .get(need.as_str())
                .cloned()
                .with_context(|| format!("missing output fingerprint for dependency `{need}`"))
        })
        .collect()
}

async fn run_dependency_script(
    runner: struo_core::Runner,
    invocation: ScriptInvocation,
    dependency_fingerprints: Vec<DependencyFingerprint>,
) -> Result<DependencyFingerprint> {
    let (input_digest, sources) = script_input_digest(
        &invocation.workspace,
        &invocation.inputs,
        &dependency_fingerprints,
        &run_fingerprint_commands(&invocation).await?,
    )?;
    // A script without outputs stands in the keys of the scripts that need it
    // by its own key, which only holds while its sources stay the same.
    let check = if invocation.outputs.is_empty() {
        let workspace = invocation.workspace.clone();
        let sources = sources.clone();
        let begin = move || struo_core::SourceCheck::begin(&workspace, sources, &[]);
        Some(tokio::task::spawn_blocking(begin).await?)
    } else {
        None
    };
    let runner = runner.with_keyed_sources(sources);
    let action =
        action_from_script_invocation(&invocation, Some(input_digest), &dependency_fingerprints)
            .await?;
    let outcome = if invocation.uncached {
        fresh_outcome(&runner, &action, false).await
    } else {
        runner.run(&action).await.map_err(Into::into)
    }
    .with_context(|| format!("executing dependency script `{}`", invocation.script_path))?;
    if outcome.result.exit_code != 0 {
        let message =
            dependency_failure_message(runner.cache(), &invocation, &outcome.result).await?;
        anyhow::bail!("{message}");
    }

    let mut digest = dependency_output_digest(&outcome);
    if let Some(check) = check.filter(|_| outcome.cache == CacheState::Miss) {
        digest = tokio::task::spawn_blocking(move || check.key_for_later_steps(digest)).await?;
    }

    Ok(DependencyFingerprint {
        script_path: invocation.script_path.as_str().to_string(),
        digest,
        outputs: invocation.outputs,
    })
}

fn dependency_output_digest(outcome: &struo_core::Outcome) -> Digest {
    let mut builder = InputDigestBuilder::new(b"struo.exec.script.dependency-output.v1\0");
    if outcome.result.outputs.is_empty() {
        builder.push_keyed(b"action", &outcome.action);
    } else {
        for (path, digest) in &outcome.result.outputs {
            let label = format!("output:{path}");
            builder.push_keyed(label.as_bytes(), digest);
        }
    }
    builder.finish()
}

async fn dependency_failure_message(
    cache: &CacheProvider,
    invocation: &ScriptInvocation,
    result: &ActionResult,
) -> Result<String> {
    let stdout = cached_blob_text(cache, result.stdout).await?;
    let stderr = cached_blob_text(cache, result.stderr).await?;
    let mut message = format!(
        "dependency script `{}` failed with exit code {}",
        invocation.script_path, result.exit_code
    );
    if !stdout.trim().is_empty() {
        message.push_str("\nstdout:\n");
        message.push_str(stdout.trim_end());
    }
    if !stderr.trim().is_empty() {
        message.push_str("\nstderr:\n");
        message.push_str(stderr.trim_end());
    }
    Ok(message)
}

async fn cached_blob_text(cache: &CacheProvider, digest: Option<Digest>) -> Result<String> {
    let Some(digest) = digest else {
        return Ok(String::new());
    };
    let (bytes, truncated) = cache
        .read_blob_limited(&digest, CHILD_OUTPUT_LIMIT, false)
        .await?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("\n... output truncated at 16 mebibytes");
    }
    Ok(text)
}

async fn run_fingerprint_commands(invocation: &ScriptInvocation) -> Result<Vec<FingerprintResult>> {
    if invocation.network.is_denied() && !invocation.fingerprints.is_empty() {
        anyhow::bail!(
            "fingerprint commands cannot enforce --network deny; replace the fingerprint with declared inputs or omit the fingerprint before running offline"
        );
    }
    let mut out = Vec::with_capacity(invocation.fingerprints.len());
    for command in &invocation.fingerprints {
        out.push(run_fingerprint_command(invocation, command).await?);
    }
    Ok(out)
}

async fn run_fingerprint_command(
    invocation: &ScriptInvocation,
    command: &str,
) -> Result<FingerprintResult> {
    let shell = fingerprint_shell();
    let cwd = invocation.cwd.resolve(&invocation.workspace);
    let mut child = tokio::process::Command::new(shell.program);
    child
        .arg(shell.command_arg)
        .arg(command)
        .env_clear()
        .current_dir(&cwd)
        .kill_on_drop(true);
    child.envs(struo_core::resolve_execution_env(
        &invocation.env,
        &invocation.workspace,
    ));

    let output = fingerprint_command_output(child, invocation.timeout_ms, command).await?;
    if output.stdout_truncated || output.stderr_truncated {
        anyhow::bail!(
            "fingerprint command `{command}` produced more than 16 mebibytes on a captured stream"
        );
    }
    let digest = fingerprint_digest(command, &output);
    if !output.status.success() {
        let mut message = format!(
            "fingerprint command `{command}` failed with {}",
            exit_status_text(output.status)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stdout.trim().is_empty() {
            message.push_str("\nstdout:\n");
            message.push_str(stdout.trim_end());
        }
        if !stderr.trim().is_empty() {
            message.push_str("\nstderr:\n");
            message.push_str(stderr.trim_end());
        }
        anyhow::bail!("{message}");
    }

    Ok(FingerprintResult {
        command: command.to_string(),
        digest,
    })
}

async fn fingerprint_command_output(
    mut child: tokio::process::Command,
    timeout_ms: Option<u64>,
    command: &str,
) -> Result<CapturedOutput> {
    let result =
        capture_tokio_command_output(&mut child, timeout_ms.map(Duration::from_millis)).await;
    match (result, timeout_ms) {
        (Err(error), Some(ms)) if error.to_string() == "child process timed out" => Err(error
            .context(format!(
                "fingerprint command `{command}` timed out after {ms}ms"
            ))),
        (result, _) => result.with_context(|| format!("running fingerprint command `{command}`")),
    }
}

fn fingerprint_shell() -> FingerprintShell {
    #[cfg(windows)]
    {
        FingerprintShell {
            program: env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string()),
            command_arg: "/C",
        }
    }

    #[cfg(not(windows))]
    {
        FingerprintShell {
            program: "/bin/sh".to_string(),
            command_arg: "-c",
        }
    }
}

fn fingerprint_digest(command: &str, output: &CapturedOutput) -> Digest {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"struo.exec.script.fingerprint.v1\0");
    buf.extend_from_slice(b"command\0");
    buf.extend_from_slice(command.as_bytes());
    buf.push(0);
    buf.extend_from_slice(b"status\0");
    buf.extend_from_slice(exit_status_text(output.status).as_bytes());
    buf.push(0);
    buf.extend_from_slice(b"stdout\0");
    buf.extend_from_slice(&output.stdout);
    buf.push(0);
    buf.extend_from_slice(b"stderr\0");
    buf.extend_from_slice(&output.stderr);
    buf.push(0);
    Digest::of_bytes(&buf)
}

fn exit_status_text(status: std::process::ExitStatus) -> String {
    status
        .code()
        .map_or_else(|| "signal".to_string(), |code| format!("exit code {code}"))
}

#[allow(clippy::too_many_arguments)]
async fn script_invocation(
    workspace: &Path,
    explicit_env: BTreeMap<String, String>,
    cwd_override: Option<WorkspacePath>,
    timeout_ms_override: Option<u64>,
    remote_override: Option<RemoteExecution>,
    sandbox: SandboxMode,
    xdg: Option<&Xdg>,
    argv: &[String],
) -> Result<ScriptInvocation> {
    let (runtime, runtime_args, script_arg, script_args) = parse_script_exec_argv(workspace, argv)?;
    let script_abs = resolve_script_abs(workspace, script_arg)?;
    let annotations = parse_script_annotations(&script_abs, script_arg)
        .with_context(|| format!("parsing struo headers for `{script_arg}`"))?;
    script_invocation_from_annotations(
        workspace,
        &script_abs,
        annotations,
        Some((runtime.as_str(), runtime_args)),
        script_args,
        explicit_env,
        cwd_override,
        timeout_ms_override,
        remote_override,
        sandbox,
        xdg,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn script_invocation_from_annotations(
    workspace: &Path,
    script_abs: &Path,
    annotations: ScriptAnnotations,
    command_runtime: Option<(&str, &[String])>,
    script_args: Vec<String>,
    explicit_env: BTreeMap<String, String>,
    cwd_override: Option<WorkspacePath>,
    timeout_ms_override: Option<u64>,
    remote_override: Option<RemoteExecution>,
    sandbox: SandboxMode,
    xdg: Option<&Xdg>,
) -> Result<ScriptInvocation> {
    let workspace =
        resolve_script_workspace(workspace, script_abs, &annotations, cwd_override.as_ref())?;
    let script_path = workspace_path_for_file(&workspace, script_abs)?;
    let (runtime, merged_runtime_args) = if let Some((runtime, runtime_args)) = command_runtime {
        if annotations.runtime != runtime {
            anyhow::bail!(
                "script `{}` declares runtime `{}` in its shebang, but the command used `{}`; invoke it with the shebang runtime, for example `struo exec -- {} {}`, or update the shebang",
                script_path,
                annotations.runtime,
                runtime,
                annotations.runtime,
                script_path
            );
        }
        (
            runtime.to_string(),
            merge_runtime_args(&annotations.runtime_args, runtime_args),
        )
    } else {
        (
            annotations.runtime.clone(),
            annotations.runtime_args.clone(),
        )
    };
    let bound = !annotations.tools.is_empty() || !annotations.uses.is_empty();
    anyhow::ensure!(
        !bound || matches!(runtime.as_str(), "sh" | "bash" | "/bin/sh" | "/usr/bin/sh" | "/bin/bash" | "/usr/bin/bash"),
        "script `{script_path}`: tool bindings require a system sh or bash runtime; use a /bin/sh wrapper and invoke the packaged interpreter through its bound path instead of `{runtime}`"
    );
    let script_dir = parent_workspace_path(&script_path)?;
    let mut inputs = resolve_script_inputs(&workspace, &script_dir, &annotations.inputs)?;
    if !inputs.iter().any(|input| input == &script_path) {
        inputs.push(script_path.clone());
    }
    inputs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    inputs.dedup();

    let needs = resolve_script_needs(&script_dir, &annotations.needs)?;
    let outputs = resolve_script_outputs(&script_dir, &annotations.outputs)?;
    let cwd = match cwd_override {
        Some(cwd) => cwd,
        None => resolve_script_cwd(&script_dir, annotations.cwd.as_deref())?,
    };
    let timeout_ms = timeout_ms_override;
    let remote = resolve_script_remote(
        &workspace,
        xdg,
        remote_override,
        annotations.remote.as_deref(),
    )?;
    let remote = match (xdg, remote) {
        (Some(xdg), Some(binding)) => {
            Some(crate::cache_provider::resolve_execution_image(&workspace, xdg, binding).await?)
        }
        (_, binding) => binding,
    };
    let env = script_env(
        &workspace,
        &runtime,
        &annotations.env_vars,
        explicit_env,
        bound || uses_provider_environment(remote.as_ref())?,
    )
    .await?;
    let output_symlink_mode = output_symlink_mode(annotations.output_symlinks.as_deref())?;

    Ok(ScriptInvocation {
        workspace,
        runtime,
        runtime_args: merged_runtime_args,
        script_path,
        script_args,
        needs,
        uses: annotations.uses,
        tools: annotations
            .tools
            .iter()
            .map(|binding| {
                let (name, target) = binding.split_once('=').expect("validated tool binding");
                (
                    name.to_owned(),
                    target.strip_prefix("./").unwrap_or(target).to_owned(),
                )
            })
            .collect(),
        uncached: annotations.uncached,
        fingerprints: annotations.fingerprints,
        inputs,
        cwd,
        env,
        outputs,
        output_symlink_mode,
        timeout_ms,
        remote,
        sandbox,
        network: NetworkPolicy::default(),
    })
}

fn parse_script_exec_argv<'a>(
    workspace: &Path,
    argv: &'a [String],
) -> Result<(String, &'a [String], &'a str, Vec<String>)> {
    let Some((runtime, rest)) = argv.split_first() else {
        anyhow::bail!(SCRIPT_EXEC_USAGE);
    };
    if rest.is_empty() {
        anyhow::bail!(SCRIPT_EXEC_USAGE);
    }
    let mut script_idx = None;
    let mut candidate_error = None;
    for (index, value) in rest.iter().enumerate() {
        match script_file_candidate(workspace, value) {
            Ok(candidate) if candidate.is_file() => {
                script_idx = Some(index);
                break;
            }
            Ok(_) => {}
            Err(err) => {
                candidate_error.get_or_insert(err);
            }
        }
    }
    let Some(script_idx) = script_idx else {
        if let Some(err) = candidate_error {
            return Err(err);
        }
        anyhow::bail!(
            "`struo exec --script` could not find a script file in `<runtime> <script> [args...]`"
        );
    };
    let script_arg = rest[script_idx].as_str();
    let runtime_args = &rest[..script_idx];
    let script_args = rest[script_idx + 1..].to_vec();
    Ok((runtime.clone(), runtime_args, script_arg, script_args))
}

fn script_file_candidate(workspace: &Path, value: &str) -> Result<PathBuf> {
    if Path::new(value).is_absolute() {
        Ok(PathBuf::from(value))
    } else {
        let ws_path = WorkspacePath::try_from(value).with_context(|| {
            format!("script path `{value}` must stay within the selected workspace")
        })?;
        Ok(ws_path.resolve(workspace))
    }
}

fn resolve_script_abs(workspace: &Path, script_arg: &str) -> Result<PathBuf> {
    let candidate = script_file_candidate(workspace, script_arg)?;
    std::fs::canonicalize(&candidate)
        .with_context(|| format!("resolving script path `{script_arg}`"))
}

fn resolve_script_workspace(
    workspace: &Path,
    script_abs: &Path,
    annotations: &ScriptAnnotations,
    cwd_override: Option<&WorkspacePath>,
) -> Result<PathBuf> {
    let canonical_workspace =
        std::fs::canonicalize(workspace).context("canonicalizing workspace root")?;
    if script_abs.starts_with(&canonical_workspace) {
        return Ok(canonical_workspace);
    }
    if cwd_override.is_some() {
        anyhow::bail!(
            "script `{}` is outside workspace `{}`; pass `-C` to select the workspace explicitly",
            script_abs.display(),
            canonical_workspace.display()
        );
    }
    infer_script_workspace(script_abs, annotations)
}

fn infer_script_workspace(script_abs: &Path, annotations: &ScriptAnnotations) -> Result<PathBuf> {
    let script_dir = script_abs.parent().ok_or_else(|| {
        anyhow::anyhow!("script `{}` has no parent directory", script_abs.display())
    })?;
    let mut ancestor = lexical_normalize(script_dir);
    for raw in &annotations.inputs {
        ancestor = shared_ancestor(ancestor, &annotation_anchor(script_dir, raw))?;
    }
    for raw in &annotations.needs {
        ancestor = shared_ancestor(ancestor, &annotation_anchor(script_dir, raw))?;
    }
    for raw in &annotations.outputs {
        ancestor = shared_ancestor(ancestor, &annotation_anchor(script_dir, raw))?;
    }
    if let Some(raw) = annotations.cwd.as_deref() {
        ancestor = shared_ancestor(ancestor, &annotation_anchor(script_dir, raw))?;
    }
    Ok(ancestor)
}

fn annotation_anchor(script_dir: &Path, raw: &str) -> PathBuf {
    let mut anchor = PathBuf::from(script_dir);
    let mut saw_component = false;
    for component in Path::new(raw).components() {
        let text = component.as_os_str().to_string_lossy();
        if has_glob(&text) {
            break;
        }
        saw_component = true;
        anchor.push(component.as_os_str());
    }
    if !saw_component {
        return lexical_normalize(script_dir);
    }
    lexical_normalize(&anchor)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn shared_ancestor(mut left: PathBuf, right: &Path) -> Result<PathBuf> {
    let right = lexical_normalize(right);
    while !right.starts_with(&left) {
        if !left.pop() {
            anyhow::bail!(
                "could not infer a workspace root that contains both `{}` and `{}`",
                left.display(),
                right.display()
            );
        }
    }
    Ok(left)
}

fn workspace_path_for_file(canonical_workspace: &Path, abs: &Path) -> Result<WorkspacePath> {
    let rel = abs
        .strip_prefix(canonical_workspace)
        .with_context(|| format!("script `{}` is outside the workspace", abs.display()))?
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    WorkspacePath::try_from(rel).context("normalizing script path")
}

fn parent_workspace_path(path: &WorkspacePath) -> Result<WorkspacePath> {
    let parent = Path::new(path.as_str())
        .parent()
        .map(|parent| {
            parent
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
        .filter(|parent| !parent.is_empty() && parent != ".")
        .unwrap_or_default();
    WorkspacePath::try_from(parent).context("normalizing script parent")
}

fn normalize_from_script_dir(script_dir: &WorkspacePath, raw: &str) -> Result<WorkspacePath> {
    let mut parts = script_dir
        .as_str()
        .split('/')
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    for component in Path::new(raw).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if parts.pop().is_none() {
                    anyhow::bail!("workspace path must not escape the workspace");
                }
            }
            std::path::Component::Normal(part) => {
                parts.push(part.to_string_lossy().into_owned());
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                anyhow::bail!("workspace path must be relative");
            }
        }
    }
    WorkspacePath::try_from(parts.join("/"))
        .with_context(|| format!("normalizing script path `{raw}`"))
}

fn resolve_script_inputs(
    workspace: &Path,
    script_dir: &WorkspacePath,
    inputs: &[String],
) -> Result<Vec<WorkspacePath>> {
    let mut out = Vec::new();
    for input in inputs {
        if has_glob(input) {
            let mut expanded = expand_script_globs(workspace, script_dir, input)?;
            out.append(&mut expanded);
            continue;
        }
        let ws_path = normalize_from_script_dir(script_dir, input)?;
        let abs = ws_path.resolve(workspace);
        if abs.is_dir() {
            for entry in walkdir::WalkDir::new(&abs)
                .into_iter()
                .filter_map(std::result::Result::ok)
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                out.push(workspace_path_for_file(workspace, entry.path())?);
            }
        } else {
            out.push(ws_path);
        }
    }
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup();
    Ok(out)
}

fn resolve_script_outputs(
    script_dir: &WorkspacePath,
    outputs: &[String],
) -> Result<Vec<WorkspacePath>> {
    outputs
        .iter()
        .map(|output| normalize_from_script_dir(script_dir, output))
        .collect()
}

fn resolve_script_needs(
    script_dir: &WorkspacePath,
    needs: &[String],
) -> Result<Vec<WorkspacePath>> {
    let mut out = needs
        .iter()
        .map(|need| normalize_from_script_dir(script_dir, need))
        .collect::<Result<Vec<_>>>()?;
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup();
    Ok(out)
}

fn resolve_script_cwd(script_dir: &WorkspacePath, raw: Option<&str>) -> Result<WorkspacePath> {
    raw.map_or_else(
        || Ok(script_dir.clone()),
        |raw| normalize_from_script_dir(script_dir, raw),
    )
}

fn expand_script_globs(
    workspace: &Path,
    script_dir: &WorkspacePath,
    pattern: &str,
) -> Result<Vec<WorkspacePath>> {
    expand_script_globs_with_limit(workspace, script_dir, pattern, MAX_SCRIPT_GLOB_MATCHES)
}

fn expand_script_globs_with_limit(
    canonical_workspace: &Path,
    script_dir: &WorkspacePath,
    pattern: &str,
    limit: usize,
) -> Result<Vec<WorkspacePath>> {
    let abs_pattern = script_dir.resolve(canonical_workspace).join(pattern);
    let pattern_str = abs_pattern
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-utf8 glob pattern: {}", abs_pattern.display()))?;
    let mut out = Vec::new();
    for entry in
        glob::glob(pattern_str).with_context(|| format!("invalid glob pattern `{pattern}`"))?
    {
        let path = entry.with_context(|| format!("glob walk failed for `{pattern}`"))?;
        if !path.is_file() {
            continue;
        }
        out.push(workspace_path_for_file(
            canonical_workspace,
            &std::fs::canonicalize(&path)?,
        )?);
        if out.len() > limit {
            anyhow::bail!(
                "glob `{pattern}` matched more than {limit} files; narrow the pattern before running it through `struo exec`"
            );
        }
    }
    out.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    out.dedup();
    Ok(out)
}

fn has_glob(value: &str) -> bool {
    value.contains('*') || value.contains('?') || value.contains('[')
}

fn has_struo_annotations(annotations: &ScriptAnnotations) -> bool {
    !annotations.needs.is_empty()
        || !annotations.tools.is_empty()
        || !annotations.uses.is_empty()
        || annotations.uncached
        || !annotations.fingerprints.is_empty()
        || !annotations.inputs.is_empty()
        || !annotations.outputs.is_empty()
        || !annotations.env_vars.is_empty()
        || annotations.cwd.is_some()
        || annotations.remote.is_some()
        || annotations.output_symlinks.is_some()
}

fn output_symlink_mode(raw: Option<&str>) -> Result<OutputSymlinkMode> {
    raw.unwrap_or("materialize-external")
        .parse()
        .map_err(anyhow::Error::msg)
        .context("parsing output-symlinks")
}

fn script_input_digest(
    workspace: &Path,
    inputs: &[WorkspacePath],
    dependencies: &[DependencyFingerprint],
    fingerprints: &[FingerprintResult],
) -> Result<(Digest, KeyedSources)> {
    let domain = if dependencies.is_empty() && fingerprints.is_empty() {
        b"struo.exec.script.input.v1\0".as_slice()
    } else {
        b"struo.exec.script.input.v2\0".as_slice()
    };
    let mut builder = InputDigestBuilder::new(domain);
    let mut sources = Vec::with_capacity(inputs.len());
    for input in inputs {
        // Scripts in `needs` have run by now, so whatever they generate exists.
        let path = input.resolve(workspace);
        anyhow::ensure!(
            path.exists() || path.is_symlink(),
            "`# struo input` names a file that does not exist: {}. \
             Paths are relative to the script's own directory",
            path.display()
        );
        let digest = struo_core::digest_source_path(workspace, input.as_str())
            .with_context(|| format!("hashing script input `{input}`"))?;
        builder.push_keyed(input.as_str().as_bytes(), &digest);
        sources.push((input.as_str().to_owned(), digest));
    }
    for dependency in dependencies {
        let label = format!("dep:{}", dependency.script_path);
        builder.push_keyed(label.as_bytes(), &dependency.digest);
    }
    for fingerprint in fingerprints {
        let label = format!("fingerprint:{}", fingerprint.command);
        builder.push_keyed(label.as_bytes(), &fingerprint.digest);
    }
    Ok((builder.finish(), sources))
}

fn merge_runtime_args(parsed: &[String], explicit: &[String]) -> Vec<String> {
    if parsed == explicit {
        return parsed.to_vec();
    }
    let mut out = parsed.to_vec();
    out.extend(explicit.iter().cloned());
    out
}

async fn script_env(
    workspace: &Path,
    runtime: &str,
    env_vars: &[String],
    explicit_env: BTreeMap<String, String>,
    isolated: bool,
) -> Result<BTreeMap<String, String>> {
    let env_keys = env_vars.iter().map(String::as_str).collect::<Vec<_>>();
    let mut out = if isolated {
        BTreeMap::new()
    } else if runtime.contains('/') {
        tool_env(&env_keys)
    } else {
        workspace_tool_env(workspace, &[runtime], &env_keys)
            .await
            .with_context(|| format!("building tool environment for script runtime `{runtime}`"))?
    };
    // The host's `PATH` differs between computers, so it is part of the key
    // only when the script lists it. One made for a pinned runtime holds that
    // runtime's version and stays.
    if !isolated && out == tool_env(&env_keys) {
        if let Some(path) = out.get_mut("PATH") {
            *path = struo_core::PATH_MARKER.to_string();
        }
    }
    for name in env_vars {
        if let Ok(value) = env::var(name) {
            out.insert(name.clone(), value);
        }
    }
    for (key, value) in explicit_env {
        out.insert(key, value);
    }
    Ok(out)
}

async fn resolve_runtime(workspace: &Path, runtime: &str) -> Result<Vec<String>> {
    // A runtime that looks like a path is run directly. This must match the
    // path detection in `graph_tools_from_parts`, which excludes both
    // separators, otherwise a backslash runtime is never installed yet
    // still gets sent through mise here.
    if runtime.contains('/') || runtime.contains('\\') {
        return Ok(vec![runtime.to_string()]);
    }
    workspace_tool_command(workspace, runtime)
        .await
        .with_context(|| format!("resolving script runtime `{runtime}`"))
}

fn host_script_path(script_path: &str, cwd: Option<&WorkspacePath>) -> Result<String> {
    let script = WorkspacePath::try_from(script_path)
        .with_context(|| format!("invalid script path `{script_path}`"))?;
    let Some(cwd) = cwd else {
        return Ok(script.as_str().to_string());
    };
    Ok(relative_path(cwd.as_str(), script.as_str()))
}

#[cfg(test)]
mod tests;
