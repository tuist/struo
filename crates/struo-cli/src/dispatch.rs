mod bootstrap;

/// Runs before any thread starts; see [`bootstrap::take_inherited`].
pub(crate) fn take_bootstrap_environment() {
    bootstrap::take_inherited();
}
mod cache_budget;
mod cache_retention;
mod resources;
pub(crate) mod warm_up;

pub(crate) use resources::pool as resource_pool;
pub(crate) use resources::{test_child_scope, with_command_resources};

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use struo_cas::CacheProvider;
use struo_core::{RemoteExecution, ResourceLimits, ResourcePool, SandboxMode, Xdg};

use crate::cli::{self, Cli, Cmd, Output};
use crate::commands;

pub(crate) async fn dispatch(cli: Cli) -> Result<ExitCode> {
    let output = Output::new(cli.format, cli.quiet)
        .with_color(cli.color)
        .with_terminal_controls(cli.terminal_controls)
        .with_verbose(cli.verbose);
    if cli.list {
        return commands::surface::print(&cli.surface_path(), output)
            .await
            .map(|()| ExitCode::SUCCESS);
    }

    let Some(mut command) = cli.command else {
        return Ok(ExitCode::SUCCESS);
    };

    crate::termination::install_forwarding();
    let directory = resolve_workspace(cli.directory)?;
    let xdg = Xdg::from_env();
    let mut resource_limits = cli
        .memory_limit
        .map_or_else(ResourceLimits::default, |memory_limit| {
            ResourceLimits::default().with_memory_bytes(memory_limit.bytes())
        });
    if let Some(cpu_limit) = cli.cpu_limit {
        resource_limits.cpu_slots = cpu_limit.get();
    }
    let resources = Arc::new(ResourcePool::new(resource_limits.clone()));
    let bare_build = matches!(
        &command,
        Cmd::Build {
            target: None,
            all: false,
            ..
        }
    );
    let native =
        struo_frontend::analysis::with_analysis_resources_blocking(resources.clone(), || {
            crate::native_invocation::prepare(&directory, &mut command)
        })?;
    let workspace = native
        .as_ref()
        .map_or(&directory, |invocation| &invocation.workspace);
    let infrastructure = if command_runs_actions(&command) {
        struo_frontend::InfrastructureSnapshot::load(workspace).ok()
    } else {
        None
    };
    let run = async {
        if commands::orchestrated::wanted(workspace, &command, output) {
            return Box::pin(commands::orchestrated::forward(
                &directory, workspace, &xdg, &command, output,
            ))
            .await;
        }
        let total_memory_bytes = resource_limits.memory_bytes;
        let uses_remote_cache = matches!(
            crate::cache_provider::resolve_config(workspace, &xdg),
            Ok(crate::cache_provider::ResolvedCacheProviderConfig::Tuist(_))
        );
        let cache_memory_bytes =
            cache_budget::configure(&mut resource_limits, &command, uses_remote_cache)?;
        tracing::debug!(
            memory_limit_bytes = total_memory_bytes,
            action_memory_budget_bytes = resource_limits.memory_bytes,
            cache_memory_budget_bytes = cache_memory_bytes,
            default_action_memory_bytes = resource_limits.default_action_memory_bytes,
            cpu_slots = resource_limits.cpu_slots,
            "resolved local resource limits"
        );
        let runs_actions = command_runs_actions(&command);
        // `run` ends with the program it starts, often by a signal, and then no
        // warm-up follows.
        if runs_actions && !matches!(command, Cmd::Run { .. }) && warm_up::enabled() {
            struo_core::expect_warm_up();
        }
        let result = resources::scope(
            resources,
            resource_limits.clone(),
            cache_memory_bytes,
            Box::pin(run_command(
                workspace,
                &xdg,
                output,
                &resource_limits,
                command,
                native.as_ref(),
                bare_build,
            )),
        )
        .await?;
        if runs_actions {
            cache_retention::spawn_if_due(&xdg, workspace, output);
            warm_up::spawn_if_pending(&xdg, workspace);
        }
        result
    };
    match infrastructure {
        Some(infrastructure) => infrastructure.scope(run).await,
        None => run.await,
    }
}

/// Whether this command runs actions, and so writes their results to the
/// local cache. These are also the commands worth marking with the
/// `--sound` opening and closing tones; informational verbs (query, cache
/// stats, help-style paths) are left silent.
fn command_runs_actions(command: &Cmd) -> bool {
    matches!(
        command,
        Cmd::Build { .. }
            | Cmd::Lint { .. }
            | Cmd::Run { .. }
            | Cmd::Test { .. }
            | Cmd::Exec { .. }
            | Cmd::Lock { .. }
            | Cmd::Compatibility { .. }
            | Cmd::PackageCompatibility { .. }
            | Cmd::BazelCompatibility { .. }
            | Cmd::CrateCompatibility { .. }
    )
}

fn resolve_workspace(directory: Option<PathBuf>) -> Result<PathBuf> {
    let workspace = match directory {
        Some(directory) => {
            struo_frontend::absolutize(directory).context("resolving workspace root")?
        }
        None => env::current_dir().context("resolving workspace root")?,
    };

    // A typo'd `-C` filename used to surface as a CAS write failure
    // because the CAS lived under `<workspace>/.struo`. With the CAS
    // moved to `$XDG_CACHE_HOME/struo/cas`, the bogus path would
    // silently run; explicit validation here keeps the loud error.
    if !workspace.is_dir() {
        anyhow::bail!(
            "struo: workspace `{}` is not a directory",
            workspace.display()
        );
    }
    Ok(workspace)
}

#[allow(
    clippy::too_many_lines,
    reason = "the exhaustive command dispatch keeps every top-level route visible in one match"
)]
async fn run_command(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    resource_limits: &ResourceLimits,
    command: Cmd,
    native: Option<&struo_frontend::NativeInvocation>,
    bare_build: bool,
) -> Result<ExitCode> {
    let resolve_configuration =
        |config: &[String]| -> Result<commands::graph::ResolvedConfiguration> {
            let mut resolved =
                commands::graph::resolve_invocation_configuration(workspace, config)?;
            if let Some(invocation) = native {
                resolved.loading.merge(&invocation.loading)?;
            }
            resolved.native_targets = native.map(|invocation| invocation.targets.clone());
            resolved.native_deferred_targets =
                native.map_or_default(|invocation| invocation.deferred_targets.clone());
            Ok(resolved)
        };
    if command_runs_actions(&command) {
        crate::sound::seed(commands::sound_seed::for_command(&command));
        crate::sound::emit(crate::sound::Event::Started);
    }
    if let Some(invocation) = command.compatibility() {
        return Box::pin(commands::compatibility::run(
            workspace,
            xdg,
            output,
            resource_limits.clone(),
            invocation,
        ))
        .await;
    }
    match command {
        Cmd::Auth { cmd } => run_auth_command(workspace, xdg, output, cmd).await,
        Cmd::Evidence { cmd } => run_evidence_command(workspace, output, cmd).await,
        Cmd::Loop { cmd } => {
            Box::pin(run_loop_command(
                workspace,
                xdg,
                output,
                resource_limits.clone(),
                cmd,
            ))
            .await
        }
        Cmd::Artifact { cmd: Some(cmd) } => {
            let config = match &cmd {
                cli::ArtifactCmd::Export { config, .. }
                | cli::ArtifactCmd::Publish { config, .. } => config,
            };
            let resolved = resolve_configuration(config)?;
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            let value = commands::artifacts::execute(
                workspace,
                &cache,
                cmd,
                resource_limits.clone(),
                &resolved,
            )
            .await?;
            commands::artifacts::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Artifact { cmd: None } => unreachable!("intermediate command handled by help"),
        Cmd::Connect {
            provider,
            account,
            project,
            create,
            dry_run,
        } => commands::connect::connect(
            workspace,
            xdg,
            output,
            commands::connect::ConnectArgs {
                provider,
                account,
                project,
                create,
                dry_run,
            },
        )
        .await
        .map(|()| ExitCode::SUCCESS),
        Cmd::Build {
            target,
            sandbox,
            verify_reproducible,
            config,
            all,
            graph_inventory,
            graph_inventory_srcs,
            graph_inventory_attrs,
            remote,
            compute,
            no_orchestrator: _,
        } => {
            anyhow::ensure!(
                !graph_inventory || output.format == crate::cli::Format::Json,
                "--graph-inventory requires --format json"
            );
            let mut resolved = resolve_configuration(&config)?;
            if let Some(target) = target.as_deref() {
                crate::native_invocation::select_script(workspace, &mut resolved, target)?;
            }
            if remote {
                let execution =
                    crate::cache_provider::resolve_execution(workspace, xdg, compute.as_deref())?;
                resolved = resolved.with_execution(
                    crate::cache_provider::resolve_execution_image(workspace, xdg, execution)
                        .await?,
                )?;
            }
            Box::pin(bootstrap::prepare(
                workspace,
                xdg,
                target.as_deref(),
                &resolved,
                resource_limits,
            ))
            .await?;
            if verify_reproducible {
                let targets = resolve_verb_targets(workspace, target, all, "build", &resolved)?;
                for target in targets {
                    let status = Box::pin(commands::graph::verify_build(
                        workspace,
                        &target,
                        sandbox,
                        resource_limits.clone(),
                        &resolved,
                        output,
                    ))
                    .await?;
                    if status != ExitCode::SUCCESS {
                        return Ok(status);
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            Box::pin(dispatch_build(
                workspace,
                xdg,
                output,
                target,
                all,
                sandbox,
                resource_limits,
                resolved,
                graph_inventory.then_some(commands::graph::InventoryProjection {
                    srcs: graph_inventory_srcs,
                    attrs: graph_inventory_attrs,
                }),
                bare_build,
            ))
            .await
        }
        Cmd::Lint {
            target,
            sandbox,
            config,
            fail_on,
            all,
        } => {
            let resolved = resolve_configuration(&config)?;
            dispatch_lint(
                workspace,
                xdg,
                output,
                target,
                all,
                sandbox,
                fail_on,
                resource_limits,
                resolved,
            )
            .await
        }
        Cmd::Run {
            trigger,
            event,
            input,
            target,
            sandbox,
            config,
            visible,
            runtime_rpc,
            runtime_rpc_socket,
            remote,
            compute,
            arguments,
        } => {
            if let Some(id) = trigger {
                let event = commands::triggers::read_input(event)?;
                let value =
                    commands::triggers::run(workspace, &id, event, resource_limits.clone()).await?;
                commands::triggers::write(output, &value).await?;
                return Ok(if value["status"] == "failed" {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                });
            }
            if let Some(id) = target.as_deref() {
                // Only a loop takes `--input`, so a graph that fails to load
                // here is this command's error only then; otherwise the
                // target's own run reports it.
                let is_loop = match commands::loops::find_loop(workspace, id) {
                    Ok(found) => found.is_some(),
                    Err(error) if !input.is_empty() => return Err(error),
                    Err(_) => false,
                };
                if is_loop {
                    let ignored = [
                        ("--sandbox", sandbox.is_some()),
                        ("--config", !config.is_empty()),
                        ("--event", event.is_some()),
                        ("--visible", visible),
                        ("--runtime-rpc", runtime_rpc || runtime_rpc_socket.is_some()),
                        ("--remote", remote || compute.is_some()),
                        ("arguments after `--`", !arguments.is_empty()),
                    ];
                    if let Some((flag, _)) = ignored.iter().find(|(_, set)| *set) {
                        anyhow::bail!(
                            "`{id}` is a loop, which runs its own steps, so {flag} does not apply; pass its inputs with `--input name=value`"
                        );
                    }
                    let inputs = commands::loops::parse_inputs(&input)?;
                    let value = commands::loops::advance(
                        workspace,
                        xdg,
                        id,
                        inputs,
                        resource_limits.clone(),
                        output,
                    )
                    .await?;
                    write_loop_value(output, &value, true).await?;
                    return Ok(match value["status"].as_str() {
                        Some("failed" | "needs_attention") => ExitCode::FAILURE,
                        _ => ExitCode::SUCCESS,
                    });
                }
            }
            if !input.is_empty() {
                anyhow::bail!(
                    "`--input` applies only to `loop` targets, and `{}` is not one",
                    target.as_deref().unwrap_or_default()
                );
            }
            let mut resolved = resolve_configuration(&config)?;
            if event.is_some() {
                resolved = resolved.with_event(commands::triggers::read_input(event)?)?;
            }
            if !remote {
                Box::pin(bootstrap::prepare(
                    workspace,
                    xdg,
                    target.as_deref(),
                    &resolved,
                    resource_limits,
                ))
                .await?;
            }
            Box::pin(dispatch_run(
                workspace,
                xdg,
                RunDispatchArgs {
                    output,
                    target,
                    visible,
                    runtime_rpc,
                    runtime_rpc_socket,
                    sandbox: sandbox.unwrap_or_default(),
                    resource_limits: resource_limits.clone(),
                    arguments,
                    remote: resolve_remote_execution(workspace, xdg, remote, compute.as_deref())?,
                    resolved,
                },
            ))
            .await
        }
        Cmd::Exec {
            sandbox,
            script,
            env,
            cwd,
            timeout_ms,
            cache_failures,
            remote,
            compute,
            network,
            argv,
            verify_reproducible,
            orchestrator,
            copy_back,
            send,
            delete_orchestrator,
        } => {
            if orchestrator {
                let orchestrators = commands::orchestrated::provider(workspace, xdg)?;
                let args = commands::orchestrated::OrchestratedArgs {
                    argv,
                    env: env
                        .into_iter()
                        .map(cli::EnvironmentAssignment::into_inner)
                        .collect(),
                    send,
                    copy_back,
                    outputs: false,
                    delete: delete_orchestrator,
                };
                return Box::pin(commands::orchestrated::run(
                    workspace,
                    xdg,
                    &*orchestrators,
                    args,
                    output,
                ))
                .await;
            }
            dispatch_exec(
                workspace,
                xdg,
                output,
                commands::exec::ExecArgs {
                    sandbox,
                    script,
                    env: env
                        .into_iter()
                        .map(cli::EnvironmentAssignment::into_inner)
                        .collect(),
                    cwd,
                    timeout_ms,
                    cache_failures,
                    resource_limits: resource_limits.clone(),
                    remote: resolve_remote_execution(workspace, xdg, remote, compute.as_deref())?,
                    network,
                    argv,
                    verify_reproducible,
                },
            )
            .await
        }
        Cmd::Cache { cmd } => run_cache_command(workspace, xdg, output, cmd, resource_limits).await,
        Cmd::Test {
            target,
            sandbox,
            config,
            remote,
            compute,
            no_orchestrator: _,
            internal_test_configuration,
            jobs,
            coverage_report,
            shard_plan,
            shard_index,
            shard_attempt,
            shard_report_revision,
            plan,
            batches,
            external_group,
            partition_index,
            internal_test_batch,
            all,
            changed_paths,
            coverage_selection,
            test_unit,
            test_batch,
            batch_test_units,
            test_batch_id,
        } => {
            let mut configuration = if let Some(path) = &internal_test_configuration {
                commands::test_schedule::Configuration::read(path)?
            } else {
                commands::test_schedule::Configuration {
                    overrides: config,
                    ..Default::default()
                }
            };
            let mut resolved = resolve_configuration(&configuration.overrides)?;
            if remote {
                let execution =
                    crate::cache_provider::resolve_execution(workspace, xdg, compute.as_deref())?;
                configuration.execution = Some(
                    crate::cache_provider::resolve_execution_image(workspace, xdg, execution)
                        .await?,
                );
            }
            if let Some(execution) = &configuration.execution {
                resolved = resolved.with_execution(execution.clone())?;
            }
            // Before the schedule's discovery snapshot is attached: the
            // snapshot does not record which seed generated each target.
            Box::pin(bootstrap::prepare(
                workspace,
                xdg,
                target.as_deref(),
                &resolved,
                resource_limits,
            ))
            .await?;
            if internal_test_configuration.is_some() {
                anyhow::ensure!(
                    configuration.path_suffix == resolved.path_suffix,
                    "test configuration changed since the schedule started"
                );
                resolved.discovery = configuration.discovery.clone();
            }
            configuration.path_suffix.clone_from(&resolved.path_suffix);
            if let Some(id) = shard_plan {
                return Box::pin(commands::test_schedule::hosted::run(
                    workspace,
                    output,
                    &id,
                    shard_index,
                    shard_attempt,
                    shard_report_revision,
                    jobs,
                    sandbox,
                    resource_limits.clone(),
                    configuration,
                    &resolved,
                ))
                .await;
            }
            Box::pin(dispatch_test(
                workspace,
                xdg,
                TestDispatchArgs {
                    output,
                    target,
                    sandbox,
                    jobs,
                    coverage_report,
                    portable: plan.map(|path| commands::test_schedule::portable::Invocation {
                        path,
                        external_group,
                        partition_index,
                    }),
                    batches,
                    internal_test_batch,
                    all,
                    changed_paths,
                    coverage_selection,
                    test_unit,
                    test_batch,
                    batch_test_units,
                    test_batch_id,
                    resource_limits: resource_limits.clone(),
                    resolved,
                    configuration,
                },
            ))
            .await
        }
        Cmd::Toolchain { cmd } => run_toolchain_command(workspace, output, cmd).await,
        Cmd::Query { expression, cmd } => {
            run_query_command(
                workspace,
                output,
                expression.as_deref(),
                cmd,
                resource_limits.clone(),
            )
            .await
        }
        Cmd::Lock {
            update,
            check,
            packages,
        } => {
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            Box::pin(commands::graph::lock::run(
                workspace,
                &cache,
                output,
                resource_limits,
                &commands::graph::lock::LockRequest {
                    update,
                    check,
                    packages,
                },
            ))
            .await
        }
        Cmd::Edit { cmd } => run_edit_command(workspace, output, cmd).await,
        Cmd::Runtime { cmd } => run_runtime_command(workspace, output, cmd).await,
        Cmd::Mcp {
            workspace: workspace_override,
            allow_run,
        } => {
            run_mcp_command(
                workspace,
                workspace_override,
                allow_run,
                resource_limits.clone(),
            )
            .await
        }
        Cmd::Reference { out } => crate::reference::generate(&out),
        Cmd::ChangeTracker => commands::change_tracker::serve(workspace, xdg).await,
        Cmd::OrchestratorCollect { root, have } => {
            commands::orchestrated::collect(&root, have.as_deref())
        }
        Cmd::OrchestratorReceive {
            archive,
            root,
            nonce,
            argv,
        } => commands::orchestrated::receive(&commands::orchestrated::ReceiveArgs {
            archive,
            root,
            nonce,
            argv,
        }),
        Cmd::WarmUp => {
            warm_up::fill(xdg, workspace, resource_limits.clone()).await;
            Ok(ExitCode::SUCCESS)
        }
        Cmd::CacheRetention => {
            cache_retention::collect(xdg, workspace).await;
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Compatibility { .. }
        | Cmd::PackageCompatibility { .. }
        | Cmd::BazelCompatibility { .. }
        | Cmd::CrateCompatibility { .. } => {
            unreachable!("compatibility commands are routed before command dispatch")
        }
    }
}

async fn run_mcp_command(
    workspace: &Path,
    workspace_override: Option<PathBuf>,
    allow_run: bool,
    resource_limits: ResourceLimits,
) -> Result<ExitCode> {
    let workspace = resolve_mcp_workspace(workspace, workspace_override)?;
    commands::mcp::serve(workspace, allow_run, resource_limits)
        .await
        .map(|()| ExitCode::SUCCESS)
}

fn resolve_mcp_workspace(workspace: &Path, workspace_override: Option<PathBuf>) -> Result<PathBuf> {
    match workspace_override {
        Some(workspace) => resolve_workspace(Some(workspace)),
        None => Ok(workspace.to_path_buf()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_build(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    target: Option<String>,
    all: bool,
    sandbox: SandboxMode,
    resource_limits: &ResourceLimits,
    mut resolved: commands::graph::ResolvedConfiguration,
    graph_inventory: Option<commands::graph::InventoryProjection>,
    bare_build: bool,
) -> Result<ExitCode> {
    if target.is_none() {
        if let Err(error) = resolved.prepare_build_selection(workspace, sandbox) {
            tracing::debug!(%error, "selection could not retain its graph; using normal loading");
        }
    }
    let targets = resolve_verb_targets(workspace, target, all, "build", &resolved)?;
    let roots = without_targets_built_by_selected_resolvers(workspace, targets.clone(), &resolved);
    resolved.finish_build_selection();
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    if bare_build
        && commands::graph::build_bare(
            workspace,
            &cache,
            output,
            &roots,
            sandbox,
            resource_limits,
            &resolved,
            graph_inventory.as_ref(),
        )
        .await?
    {
        commands::artifacts::after_build(
            workspace,
            &cache,
            &targets,
            sandbox,
            resource_limits.clone(),
            &resolved,
            output,
        )
        .await?;
        return Ok(ExitCode::SUCCESS);
    }
    // Both build paths signal failure exclusively through `Err`. If that
    // contract ever weakens to "may return Ok(ExitCode::from(nonzero))",
    // this needs to inspect the exit code before publishing.
    // Publishing still covers every requested target, including those the
    // resolver roots build.
    if let [target] = roots.as_slice() {
        let _ = Box::pin(commands::graph::build(
            workspace,
            &cache,
            output,
            target,
            sandbox,
            resource_limits.clone(),
            &resolved,
            graph_inventory.as_ref(),
        ))
        .await?;
    } else {
        // Several roots share one session, so the closure they have in
        // common is loaded, expanded, and looked up once.
        Box::pin(commands::graph::build_roots(
            workspace,
            &cache,
            output,
            &roots,
            sandbox,
            resource_limits.clone(),
            &resolved,
            graph_inventory.as_ref(),
        ))
        .await?;
    }
    commands::artifacts::after_build(
        workspace,
        &cache,
        &targets,
        sandbox,
        resource_limits.clone(),
        &resolved,
        output,
    )
    .await?;
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_lint(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    target: Option<String>,
    all: bool,
    sandbox: SandboxMode,
    fail_on: struo_core::LintSeverity,
    resource_limits: &ResourceLimits,
    resolved: commands::graph::ResolvedConfiguration,
) -> Result<ExitCode> {
    let targets = resolve_verb_targets(workspace, target, all, "lint", &resolved)?;
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    let mut any_failed = false;
    for target in &targets {
        let fails = Box::pin(commands::graph::lint_returning_fails(
            workspace,
            &cache,
            output,
            target,
            sandbox,
            fail_on,
            resource_limits.clone(),
            &resolved,
        ))
        .await?;
        if fails {
            any_failed = true;
        }
    }
    Ok(if any_failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

#[allow(clippy::struct_excessive_bools)]
struct TestDispatchArgs {
    output: Output,
    target: Option<String>,
    sandbox: SandboxMode,
    jobs: Option<usize>,
    coverage_report: bool,
    portable: Option<commands::test_schedule::portable::Invocation>,
    batches: Vec<String>,
    internal_test_batch: bool,
    all: bool,
    changed_paths: Vec<String>,
    coverage_selection: bool,
    test_unit: Option<String>,
    test_batch: Option<String>,
    batch_test_units: Vec<String>,
    test_batch_id: Option<String>,
    resource_limits: ResourceLimits,
    resolved: commands::graph::ResolvedConfiguration,
    configuration: commands::test_schedule::Configuration,
}

#[allow(clippy::too_many_lines)]
async fn dispatch_test(
    workspace: &Path,
    xdg: &Xdg,
    mut args: TestDispatchArgs,
) -> Result<ExitCode> {
    if let Some(mut invocation) = args.portable {
        if invocation.path.is_relative() {
            invocation.path = std::env::current_dir()?.join(&invocation.path);
        }
        let cache = crate::cache_provider::resolve(workspace, xdg)?;
        let (graph, loading, observations) =
            args.resolved.load_graph_with_observations(workspace)?;
        args.resolved.loading = loading;
        args.resolved.resolution_observations = observations;
        let (graph, handoff) = commands::graph::resolve_definitions(
            workspace,
            &cache,
            graph,
            args.sandbox,
            args.resource_limits.clone(),
            &args.resolved,
            commands::graph::DefinitionScope::All,
        )
        .await?;
        args.configuration.discovery = handoff.clone();
        args.resolved.discovery = handoff;
        if args.internal_test_batch {
            return invocation
                .run_batch(
                    workspace,
                    &graph,
                    args.output,
                    &args.batches,
                    args.sandbox,
                    args.resource_limits,
                    &args.resolved,
                )
                .await;
        }
        return commands::test_schedule::portable::run(
            workspace,
            graph,
            args.output,
            invocation,
            &args.batches,
            args.jobs,
            args.sandbox,
            args.resource_limits,
            args.configuration,
        )
        .await;
    }
    if !args.batch_test_units.is_empty() {
        let target = resolve_required_target(workspace, args.target)?;
        let cache = crate::cache_provider::resolve(workspace, xdg)?;
        return Box::pin(commands::graph::test_with_filters(
            workspace,
            &cache,
            args.output,
            &target,
            args.sandbox,
            &args.batch_test_units,
            args.test_batch_id.as_deref(),
            args.resource_limits,
            args.resolved,
            None,
            args.configuration.units_discovered,
            None,
        ))
        .await;
    }
    if args.target.is_some()
        && !args.all
        && args.changed_paths.is_empty()
        && args.jobs.is_none()
        && args.test_unit.is_none()
        && args.test_batch.is_none()
        && !args.coverage_report
        && !args.coverage_selection
        && args
            .target
            .as_deref()
            .map(|target| resolve_selected_targets(workspace, target))
            .transpose()?
            .is_some_and(|targets| targets.len() == 1)
    {
        let target = resolve_required_target(workspace, args.target.clone())?;
        let cache = crate::cache_provider::resolve(workspace, xdg)?;
        let result = Box::pin(commands::graph::test(
            workspace,
            &cache,
            args.output,
            &target,
            args.sandbox,
            args.resource_limits.clone(),
            args.resolved.clone(),
        ))
        .await;
        // A suite a resolver emitted is only known once the graph loads; its
        // tests run through a test plan like any set of targets.
        if !result.as_ref().is_err_and(|error| {
            error
                .downcast_ref::<commands::graph::ForwardsTo>()
                .is_some()
        }) {
            return result;
        }
    }
    let (graph, loading, observations) = args
        .resolved
        .load_graph_with_observations(workspace)
        .context("loading graph")?;
    args.resolved.loading = loading;
    args.resolved.resolution_observations = observations;
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    let explicit_target = args
        .target
        .as_deref()
        .map(|target| resolve_target_arg(workspace, target))
        .transpose()?;
    let scope = if let Some(target) = &explicit_target {
        commands::graph::DefinitionScope::Explicit(target)
    } else if args.all || !args.changed_paths.is_empty() {
        commands::graph::DefinitionScope::All
    } else {
        commands::graph::DefinitionScope::Default
    };
    let (graph, handoff) = commands::graph::resolve_definitions(
        workspace,
        &cache,
        graph,
        args.sandbox,
        args.resource_limits.clone(),
        &args.resolved,
        scope,
    )
    .await?;
    args.configuration.discovery = handoff.clone();
    args.resolved.discovery = handoff;
    let plan = match args.target {
        Some(target) => {
            let target = resolve_target_arg(workspace, &target)?;
            if let Some(test_batch) = args.test_batch {
                commands::query::test_plan::explicit_batch_plan(
                    workspace,
                    &graph,
                    &target,
                    &test_batch,
                )?
            } else if let Some(test_unit) = args.test_unit {
                commands::query::explicit_test_unit_plan_with_graph(
                    workspace, &graph, &target, &test_unit,
                )?
            } else {
                let targets = struo_frontend::forwarded_selection(workspace, &target)?;
                let schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
                let mut targets = struo_frontend::forwarded_in_graph(&graph, &schemas, &targets);
                if targets.is_empty() {
                    anyhow::bail!("`{target}` names no tests; add targets to its `tests`");
                }
                if targets.len() > 1 {
                    targets = commands::query::without_incompatible(&graph, targets);
                }
                commands::query::explicit_test_plan_with_graph(workspace, &graph, &targets)?
            }
        }
        None if args.all || !args.changed_paths.is_empty() => {
            commands::query::test_plan_for_paths_with_graph(workspace, &graph, &args.changed_paths)?
        }
        None => {
            let resolver_kinds = struo_frontend::target_kind_schemas_for_workspace(workspace)?
                .into_iter()
                .filter(struo_frontend::TargetKindSchema::expands_graph)
                .map(|schema| schema.kind)
                .collect();
            let plan =
                commands::query::default_test_plan_with_graph(workspace, &graph, &resolver_kinds)?;
            // With nothing selected, an empty plan means a resolver that would
            // have emitted the tests failed, and that failure is the answer.
            if plan.batches.is_empty() {
                if let Some(diagnostic) = graph
                    .iter()
                    .filter(|target| resolver_kinds.contains(&target.kind))
                    .flat_map(|target| &target.diagnostics)
                    .next()
                {
                    return Err(struo_frontend::analysis::AnalysisFailure {
                        diagnostic: diagnostic.clone(),
                    }
                    .into());
                }
            }
            plan
        }
    };
    let plan = if args.coverage_selection {
        anyhow::ensure!(
            args.all || !args.changed_paths.is_empty(),
            "--coverage-selection narrows `--all` or `--changed-path` selections"
        );
        let graph_files = args.resolved.loading.workspace_files(workspace)?;
        let (plan, impact_runs) = commands::test_coverage::narrow(
            workspace,
            &graph,
            &graph_files,
            plan,
            args.resource_limits.clone(),
            true,
        )
        .await?;
        return Box::pin(commands::test_coverage::run_selected(
            workspace,
            graph,
            args.output,
            plan,
            impact_runs,
            args.jobs,
            args.sandbox,
            args.resource_limits,
            args.configuration,
        ))
        .await;
    } else {
        plan
    };
    if args.coverage_report {
        return Box::pin(commands::test_coverage::run(
            workspace,
            graph,
            args.output,
            plan,
            args.jobs,
            args.sandbox,
            args.resource_limits,
            args.configuration,
            args.all,
        ))
        .await;
    }
    Box::pin(commands::test_schedule::run(
        workspace,
        Some(graph),
        args.output,
        plan,
        args.jobs,
        args.sandbox,
        args.resource_limits,
        args.configuration,
    ))
    .await
}

async fn run_toolchain_command(
    workspace: &Path,
    output: Output,
    command: Option<cli::ToolchainCmd>,
) -> Result<ExitCode> {
    match command {
        Some(cli::ToolchainCmd::Inspect { platform }) => {
            commands::toolchain::inspect(workspace, output, platform.as_deref())
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        None => anyhow::bail!("toolchain subcommand required"),
    }
}

#[allow(clippy::too_many_lines)]
async fn run_query_command(
    workspace: &Path,
    output: Output,
    expression: Option<&str>,
    command: Option<cli::QueryCmd>,
    resource_limits: ResourceLimits,
) -> Result<ExitCode> {
    match command {
        Some(cli::QueryCmd::Docs { query, page }) => {
            commands::query::docs::run(output, query.as_deref(), page.as_deref())
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Workspace) => commands::query::workspace(workspace, output)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::Workflows { at, event }) => {
            let event = event
                .map(|path| commands::triggers::read_input(Some(path)))
                .transpose()?;
            let value = commands::workflows::list(workspace, at.as_deref(), event)?;
            if output.format == cli::Format::Human {
                use tokio::io::AsyncWriteExt;
                let mut stdout = tokio::io::stdout();
                stdout
                    .write_all(commands::workflows::render(&value).as_bytes())
                    .await?;
                stdout.flush().await?;
            } else {
                commands::triggers::write(output, &value).await?;
            }
            Ok(if value["diagnostics"] == serde_json::json!([]) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Some(cli::QueryCmd::Triggers) => {
            let value = commands::triggers::list(workspace)?;
            commands::triggers::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::ValidateTrigger { file }) => {
            let value = commands::triggers::validate(commands::triggers::read_input(file)?)?;
            commands::triggers::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::TriggerPlan { id, file }) => {
            let event = commands::triggers::read_input(Some(file))?;
            let value = commands::triggers::plan(workspace, &id, event)?;
            commands::triggers::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Targets { target, kind }) => {
            commands::query::targets(workspace, output, target.as_deref(), kind.as_deref())
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Verbs { target }) => commands::query::verbs(workspace, output, &target)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::Artifacts { target }) => {
            let target = resolve_target_arg(workspace, &target)?;
            let value = commands::graph::artifacts::query(workspace, &target)?;
            commands::artifacts::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Schema { kind }) => commands::query::schema(workspace, output, &kind)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::Example { kind, slug }) => {
            commands::query::example(workspace, output, &kind, &slug)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::TargetKinds { query }) => {
            commands::query::target_kinds(workspace, output, query.as_deref())
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::ModuleContract) => commands::query::module_contract(output)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::ExternalSource { url, max_bytes }) => {
            commands::query::external_source(output, &url, max_bytes)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Target { target }) => {
            commands::query::target(workspace, output, &target)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::GraphFingerprint {
            no_sources,
            no_toolchain,
            no_manifest,
        }) => {
            let options = commands::fingerprint::GraphFingerprintOptions {
                include_sources: !no_sources,
                include_toolchain: !no_toolchain,
                include_manifest: !no_manifest,
            };
            commands::query::graph_fingerprint(workspace, output, options)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::GraphRepro { output: directory }) => {
            commands::query::graph_repro(workspace, output, directory.as_deref())
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::ToolchainFacts { instance }) => {
            let value = commands::toolchain_facts::status_value(workspace, instance.as_deref())?;
            commands::toolchain_facts::write(output, &value).await
        }
        Some(cli::QueryCmd::CheckToolchainFacts {
            instance,
            executors,
        }) => {
            let value =
                commands::toolchain_facts::check_value(workspace, instance.as_deref(), &executors)?;
            commands::toolchain_facts::write(output, &value).await
        }
        Some(cli::QueryCmd::Tests) => commands::query::tests(workspace, output)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::AffectedTests { changed_paths }) => {
            commands::query::affected_tests(workspace, output, &changed_paths)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::TestPlan {
            changed_paths,
            target,
            coverage_selection,
            shards,
            reference,
        }) => {
            if let Some(shards) = shards {
                return commands::test_schedule::hosted::plan(
                    workspace,
                    output,
                    &changed_paths,
                    target.as_deref(),
                    shards,
                    reference,
                    coverage_selection,
                    resource_limits,
                )
                .await
                .map(|()| ExitCode::SUCCESS);
            }
            commands::query::test_plan_request(
                workspace,
                output,
                &changed_paths,
                target.as_deref(),
                coverage_selection,
                resource_limits,
            )
            .await
            .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::TestResults {
            target,
            summary_only,
            case,
            attempt,
        }) => commands::query::test_results(
            workspace,
            output,
            &target,
            summary_only,
            case.as_deref(),
            attempt.as_deref(),
        )
        .await
        .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::TestManifest { target }) => {
            commands::query::test_manifest(workspace, output, &target)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::TestAttempts { target, limit }) => {
            commands::query::test_attempts(workspace, output, target.as_deref(), limit)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Evidence {
            subject,
            limit,
            record_type,
            status,
            concluded_by,
            at,
            stale,
            all,
        }) => commands::query::evidence(
            workspace,
            output,
            commands::query::EvidenceQuery {
                subject,
                limit,
                record_type,
                status,
                concluded_by,
                at,
                stale,
                all,
                default_findings_limit: 100,
                remember_checks: true,
            },
        )
        .await
        .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::LoopRuns { loop_target, limit }) => {
            let value =
                commands::loops::runs(workspace, loop_target.as_deref(), limit.unwrap_or(20))?;
            write_loop_value(output, &value, false).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::LoopAudit { run, step }) => {
            let value = commands::loops::audit(workspace, &run, step.as_deref())?;
            write_loop_value(output, &value, false).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Verification { id }) => {
            let report = commands::verification::load(workspace, &id)?;
            let _ = commands::verification::write(&report, output).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::ValidateTarget { file }) => {
            commands::query::validate_target(workspace, output, file)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::Script { path }) => commands::query::script(workspace, output, &path)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::ValidateWorkspace) => {
            commands::query::validate_workspace(workspace, output)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::QueryCmd::ValidateActions {
            target,
            verb,
            action,
        }) => commands::query::validate_actions(workspace, output, &target, &verb, action)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::QueryCmd::ValidateModule { path }) => {
            commands::query::validate_module(workspace, output, &path)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        None if let Some(expression) = expression => {
            commands::query::expression(workspace, output, expression)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        None => anyhow::bail!("query subcommand required"),
    }
}

async fn run_edit_command(
    workspace: &Path,
    output: Output,
    command: Option<cli::EditCmd>,
) -> Result<ExitCode> {
    match command {
        Some(cli::EditCmd::Sources {
            file,
            outputs,
            check,
        }) => commands::edit::sources(workspace, output, file, outputs, check)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::EditCmd::RecoverSources) => commands::edit::recover_sources(workspace, output)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::EditCmd::Triggers { file }) => {
            let value = commands::triggers::edit(workspace, commands::triggers::read_input(file)?)?;
            commands::triggers::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::EditCmd::ActivateTriggers { revision }) => {
            let value = commands::triggers::activate(workspace, &revision)?;
            commands::triggers::write(output, &value).await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::EditCmd::Apply { file }) => commands::edit::apply(workspace, output, file)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::EditCmd::RefreshToolchainFacts {
            instances,
            executors,
            verify,
            force,
        }) => {
            let options = commands::toolchain_facts::RefreshOptions {
                instances,
                executors,
                verify,
                force,
            };
            let value = commands::toolchain_facts::refresh_value(workspace, &options)?;
            commands::toolchain_facts::write(output, &value).await
        }
        Some(cli::EditCmd::Toolchain {
            instance,
            family,
            select,
            platforms,
            components,
            clear_components,
            facts,
            default,
            no_default,
            remove,
        }) => {
            let edit = commands::toolchain_facts::cli_edit(
                instance,
                family,
                &select,
                platforms,
                components,
                clear_components,
                facts,
                default,
                no_default,
                remove,
            )?;
            let value = commands::toolchain_facts::edit_value(workspace, &edit)?;
            commands::toolchain_facts::write(output, &value).await
        }
        None => anyhow::bail!("edit subcommand required"),
    }
}

async fn run_runtime_command(
    workspace: &Path,
    output: Output,
    command: Option<cli::RuntimeCmd>,
) -> Result<ExitCode> {
    match command {
        Some(cli::RuntimeCmd::Worker {
            listen,
            root,
            options,
            token_file,
            private_proc_mounts: _,
        }) => commands::runtime::worker::run(listen, root, &options, &token_file)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::RuntimeCmd::Start { target }) => {
            let target = resolve_required_target(workspace, target)?;
            commands::runtime::start(workspace, output, &target).await
        }
        Some(cli::RuntimeCmd::Status { session }) => {
            commands::runtime::status(workspace, output, &session).await
        }
        Some(cli::RuntimeCmd::Logs {
            session,
            source,
            cursor,
            limit,
        }) => {
            commands::runtime::logs(
                workspace,
                output,
                &session,
                source.as_deref(),
                cursor.as_deref(),
                limit,
            )
            .await
        }
        Some(cli::RuntimeCmd::Stop { session }) => {
            commands::runtime::stop(workspace, output, &session).await
        }
        Some(cli::RuntimeCmd::Rpc {
            session_dir,
            socket,
        }) => commands::runtime::rpc(&session_dir, socket.as_deref())
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::RuntimeCmd::Supervise {
            session_dir,
            target,
        }) => commands::runtime::supervise(workspace, &session_dir, &target),
        None => anyhow::bail!("runtime subcommand required"),
    }
}

async fn run_auth_command(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    command: Option<cli::AuthCmd>,
) -> Result<ExitCode> {
    match command {
        Some(cli::AuthCmd::Login {
            provider,
            no_browser,
        }) => commands::auth::login(workspace, xdg, &provider, !no_browser, output)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::AuthCmd::Logout { provider }) => {
            commands::auth::logout(workspace, xdg, &provider, output)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        None => anyhow::bail!("auth subcommand required"),
    }
}

async fn run_loop_command(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    resource_limits: ResourceLimits,
    command: Option<cli::LoopCmd>,
) -> Result<ExitCode> {
    let value = match command {
        Some(cli::LoopCmd::Answer {
            loop_target,
            step,
            answer,
            note,
            input,
            run,
        }) => {
            let mut answer =
                serde_json::from_str(&answer).unwrap_or(serde_json::Value::String(answer));
            if let Some(note) = note {
                answer = serde_json::json!({"ok": answer, "note": note});
            }
            if let Some(run) = run {
                commands::loops::answer_on_server(workspace, xdg, &run, &step, &answer).await?
            } else {
                let inputs = commands::loops::parse_inputs(&input)?;
                commands::loops::answer(workspace, &loop_target, &inputs, &step, answer)?
            }
        }
        Some(cli::LoopCmd::Grant {
            loop_target,
            grant,
            input,
        }) => {
            let inputs = commands::loops::parse_inputs(&input)?;
            commands::loops::grant(workspace, &loop_target, &inputs, &grant)?
        }
        Some(cli::LoopCmd::Start {
            loop_target,
            at,
            input,
            restart,
        }) => {
            let inputs = commands::loops::parse_inputs(&input)?;
            commands::loops::start(workspace, xdg, &loop_target, &at, &inputs, restart).await?
        }
        Some(cli::LoopCmd::Continue { run }) => {
            commands::loops::continue_run(workspace, xdg, &run).await?
        }
        Some(cli::LoopCmd::Work {
            run,
            launch_token_file,
        }) => {
            let value = commands::loops::work(
                workspace,
                xdg,
                &run,
                &launch_token_file,
                resource_limits,
                output,
            )
            .await?;
            write_loop_value(output, &value, true).await?;
            return Ok(match value["status"].as_str() {
                Some("failed" | "needs_attention") => ExitCode::FAILURE,
                _ => ExitCode::SUCCESS,
            });
        }
        Some(cli::LoopCmd::Activation { publish }) => {
            commands::loops::activation(workspace, xdg, publish).await?
        }
        Some(cli::LoopCmd::Rebase { loop_target, input }) => {
            let inputs = commands::loops::parse_inputs(&input)?;
            commands::loops::rebase(workspace, &loop_target, &inputs)?
        }
        None => anyhow::bail!(
            "loop subcommand required: answer, grant, start, continue, work, activation, or rebase"
        ),
    };
    write_loop_value(output, &value, false).await?;
    Ok(ExitCode::SUCCESS)
}

async fn write_loop_value(output: Output, value: &serde_json::Value, report: bool) -> Result<()> {
    if output.format == cli::Format::Human {
        use tokio::io::AsyncWriteExt;
        let body = if report {
            commands::loops::render_report(value)
        } else if let Some(next) = value["next"].as_str() {
            format!("Next: {next}\n")
        } else {
            return commands::triggers::write(output, value).await;
        };
        let mut stdout = tokio::io::stdout();
        stdout.write_all(body.as_bytes()).await?;
        stdout.flush().await?;
        return Ok(());
    }
    commands::triggers::write(output, value).await
}

async fn run_evidence_command(
    workspace: &Path,
    output: Output,
    command: Option<cli::EvidenceCmd>,
) -> Result<ExitCode> {
    use commands::evidence::findings;
    match command {
        Some(cli::EvidenceCmd::Record {
            findings: path,
            concluded_by,
            model,
            served_model,
            subject,
            revision,
            whole_tree,
        }) => findings::record(
            workspace,
            output,
            findings::RecordRequest {
                findings: path,
                concluded_by,
                model,
                served_model,
                subject,
                revision: revision.unwrap_or_else(|| "HEAD".to_string()),
                whole_tree,
            },
        )
        .await
        .map(|()| ExitCode::SUCCESS),
        Some(cli::EvidenceCmd::Export { since }) => findings::export(workspace, &since)
            .await
            .map(|()| ExitCode::SUCCESS),
        Some(cli::EvidenceCmd::Import { file, from }) => {
            findings::import(workspace, output, &file, from)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        None => anyhow::bail!("evidence subcommand required: record, export, or import"),
    }
}

#[allow(clippy::too_many_lines)]
async fn run_cache_command(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    command: Option<cli::CacheCmd>,
    resource_limits: &ResourceLimits,
) -> Result<ExitCode> {
    match command {
        Some(cli::CacheCmd::Serve {
            listen,
            data_dir,
            token_file,
            max_size,
        }) => {
            commands::cache::serve::run(
                listen,
                &data_dir,
                &token_file,
                max_size.bytes(),
                resource_limits,
            )
            .await?;
            Ok(ExitCode::SUCCESS)
        }
        Some(cli::CacheCmd::Stats) => {
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            commands::cache::print_stats(&cache, cache_retention::cap_bytes(workspace)?, output)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::CacheCmd::Gc { max_size, dry_run }) => {
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            let cap = match max_size {
                Some(size) => size.bytes(),
                None => match cache_retention::cap_bytes(workspace)? {
                    0 => cli::DEFAULT_CACHE_SIZE_CAP_BYTES,
                    cap => cap,
                },
            };
            commands::cache::gc(&cache, cap, dry_run, output)
                .await
                .map(|()| ExitCode::SUCCESS)
        }
        Some(cli::CacheCmd::Blob { cmd }) => {
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            match cmd {
                Some(cli::CacheBlobCmd::Put { path }) => commands::cache::put_blob(
                    &cache,
                    path.as_deref(),
                    cache_retention::cap_bytes(workspace)?,
                    output,
                )
                .await
                .map(|()| ExitCode::SUCCESS),
                Some(cli::CacheBlobCmd::Get {
                    digest,
                    output: output_path,
                }) => commands::cache::get_blob(&cache, digest, output_path.as_deref(), output)
                    .await
                    .map(|()| ExitCode::SUCCESS),
                Some(cli::CacheBlobCmd::Exists { digest }) => {
                    commands::cache::exists_blob(&cache, digest, output).await
                }
                None => anyhow::bail!("cache blob subcommand required"),
            }
        }
        Some(cli::CacheCmd::Action { cmd }) => {
            let cache = crate::cache_provider::resolve(workspace, xdg)?;
            match cmd {
                Some(cli::CacheActionCmd::Get {
                    action,
                    inputs,
                    if_success,
                }) => commands::cache::get_action(&cache, action, inputs, if_success, output).await,
                Some(cli::CacheActionCmd::Put {
                    action,
                    inputs,
                    exit_code,
                    stdout,
                    stderr,
                    outputs,
                }) => commands::cache::put_action(
                    &cache,
                    action,
                    inputs,
                    exit_code,
                    stdout,
                    stderr,
                    outputs
                        .into_iter()
                        .map(cli::OutputDigest::into_inner)
                        .collect(),
                    cache_retention::cap_bytes(workspace)?,
                    output,
                )
                .await
                .map(|()| ExitCode::SUCCESS),
                Some(cli::CacheActionCmd::Forget { action }) => {
                    commands::cache::forget_action(&cache, action, output)
                        .await
                        .map(|()| ExitCode::SUCCESS)
                }
                None => anyhow::bail!("cache action subcommand required"),
            }
        }
        None => anyhow::bail!("cache subcommand required"),
    }
}

struct RunDispatchArgs {
    output: Output,
    target: Option<String>,
    visible: bool,
    runtime_rpc: bool,
    runtime_rpc_socket: Option<PathBuf>,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    arguments: Vec<String>,
    remote: Option<RemoteExecution>,
    resolved: commands::graph::ResolvedConfiguration,
}

async fn dispatch_run(workspace: &Path, xdg: &Xdg, args: RunDispatchArgs) -> Result<ExitCode> {
    let RunDispatchArgs {
        output,
        target,
        visible,
        runtime_rpc,
        runtime_rpc_socket,
        sandbox,
        resource_limits,
        arguments,
        remote,
        mut resolved,
    } = args;
    let resolved_target = resolve_required_target(workspace, target.clone())?;
    if let Some((graph, loading)) = commands::graph::load_graph_for_verb_with_configuration(
        workspace,
        &resolved_target,
        "run",
        &resolved,
    )? {
        resolved.loading = loading;
        if runtime_rpc || runtime_rpc_socket.is_some() {
            anyhow::bail!("--runtime-rpc is only supported for executable script targets");
        }
        if remote.is_some() {
            anyhow::bail!("--remote is only supported for executable script targets");
        }
        let cache = crate::cache_provider::resolve(workspace, xdg)?;
        // Keep dispatch_run's future below clippy's large_futures limit.
        return Box::pin(commands::graph::run(
            workspace,
            &cache,
            graph,
            output,
            &resolved_target,
            commands::graph::GraphRunOptions { visible, arguments },
            sandbox,
            resource_limits,
            &resolved,
        ))
        .await;
    }
    if visible || !arguments.is_empty() {
        commands::util::find_target(workspace, &resolved_target)?;
    }
    if !arguments.is_empty() {
        anyhow::bail!("arguments after `--` are only supported for graph run targets");
    }
    if visible {
        anyhow::bail!("--visible is only supported for graph run targets");
    }
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    run_target_command(
        workspace,
        &cache,
        output,
        Some(resolved_target),
        runtime_rpc,
        runtime_rpc_socket,
        sandbox,
        resource_limits,
        remote,
    )
    .await
}

async fn dispatch_exec(
    workspace: &Path,
    xdg: &Xdg,
    output: Output,
    args: commands::exec::ExecArgs,
) -> Result<ExitCode> {
    let cache = crate::cache_provider::resolve(workspace, xdg)?;
    Box::pin(commands::exec::exec(workspace, xdg, &cache, args, output)).await
}

#[allow(clippy::too_many_arguments)]
async fn run_target_command(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    target: Option<String>,
    runtime_rpc: bool,
    runtime_rpc_socket: Option<PathBuf>,
    sandbox: SandboxMode,
    resource_limits: ResourceLimits,
    remote: Option<RemoteExecution>,
) -> Result<ExitCode> {
    let target = resolve_required_target(workspace, target)?;
    commands::run::run(
        workspace,
        cache,
        &target,
        commands::run::RunArgs {
            output,
            runtime_rpc,
            runtime_rpc_socket,
            sandbox,
            resource_limits,
            remote,
        },
    )
    .await
}

fn resolve_remote_execution(
    workspace: &Path,
    xdg: &Xdg,
    remote: bool,
    compute: Option<&str>,
) -> Result<Option<RemoteExecution>> {
    if remote {
        crate::cache_provider::resolve_execution(workspace, xdg, compute).map(Some)
    } else {
        Ok(None)
    }
}

fn resolve_required_target(workspace: &Path, target: Option<String>) -> Result<String> {
    let raw = target.context("missing target")?;
    let id = resolve_target_arg(workspace, &raw)?;
    match resolve_selected_targets(workspace, &raw)?.as_slice() {
        [single] => Ok(single.clone()),
        [] => Ok(id),
        several => anyhow::bail!(
            "`{raw}` stands for several targets ({}); name one of them",
            several.join(", ")
        ),
    }
}

/// The targets a command-line target stands for: itself, or the targets an
/// `alias` or `test_suite` forwards to.
fn resolve_selected_targets(workspace: &Path, raw: &str) -> Result<Vec<String>> {
    let id = resolve_target_arg(workspace, raw)?;
    let targets =
        struo_frontend::forwarded_selection(workspace, &id).context("resolving target argument")?;
    if targets.is_empty() {
        anyhow::bail!("`{raw}` names no targets; add targets to its `tests` or `actual`");
    }
    Ok(targets)
}

/// Building a resolver root builds every target it materialized, so building
/// those targets again on their own only repeats their uncached actions.
fn without_targets_built_by_selected_resolvers(
    workspace: &Path,
    targets: Vec<String>,
    resolved: &commands::graph::ResolvedConfiguration,
) -> Vec<String> {
    if targets.len() < 2 {
        return targets;
    }
    let (Ok(graph), Ok(schemas)) = (
        resolved.load_graph(workspace),
        struo_frontend::target_kind_schemas_for_workspace(workspace),
    ) else {
        return targets;
    };
    let resolver_kinds = schemas
        .into_iter()
        .filter(struo_frontend::TargetKindSchema::expands_graph)
        .map(|schema| schema.kind)
        .collect::<std::collections::BTreeSet<_>>();
    let selected = targets
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let built = graph
        .iter()
        .filter(|target| {
            resolver_kinds.contains(&target.kind) && selected.contains(target.label.id.as_str())
        })
        .flat_map(|root| root.dependency_ids().cloned())
        .collect::<std::collections::BTreeSet<_>>();
    targets
        .into_iter()
        .filter(|target| !built.contains(target))
        .collect()
}

fn resolve_verb_targets(
    workspace: &Path,
    target: Option<String>,
    all: bool,
    verb: &str,
    resolved: &commands::graph::ResolvedConfiguration,
) -> Result<Vec<String>> {
    if let Some(target) = target {
        let targets = resolve_selected_targets(workspace, &target)?;
        if targets.len() < 2 {
            return Ok(targets);
        }
        let graph = resolved.load_graph(workspace).context("loading graph")?;
        return Ok(commands::query::without_incompatible(&graph, targets));
    }
    if all {
        let targets = all_targets_with_verb(workspace, verb, resolved)?;
        if targets.is_empty() {
            anyhow::bail!(
                "no {verb}-capable target was found in the graph; \
                 pass `struo {verb} <target>` using an id from `struo query targets`",
            );
        }
        return Ok(targets);
    }
    let selection = select_workspace_owned(workspace, verb, resolved)?;
    if !selection.targets.is_empty() {
        return Ok(selection.targets);
    }
    match selection.resolver_candidates.as_slice() {
        [] => {
            let graph = resolved.load_graph(workspace)?;
            if graph.is_empty() {
                anyhow::bail!(
                    "nothing to {verb}, because this workspace has no targets. {}",
                    commands::suggest::NO_TARGETS_HELP
                );
            }
            let declared = resolved.workspace_targets_recorded(workspace)?.0;
            let named = declared
                .iter()
                .map(struo_frontend::Target::id)
                .filter(|id| {
                    graph.iter().any(|target| {
                        &target.label.id == id
                            && target.verbs.iter().any(|declared| declared.name == verb)
                    })
                })
                .collect::<Vec<_>>();
            if let Some(first) = named.first() {
                anyhow::bail!(
                    "`struo {verb}` without a name leaves out targets that only `struo.star` declares: {}. \
                     Name the ones you want, such as `struo {verb} {first}`, \
                     or run `struo {verb} --all`",
                    commands::suggest::quoted(
                        &named.iter().take(5).map(String::as_str).collect::<Vec<_>>()
                    ),
                );
            }
            anyhow::bail!(
                "nothing to {verb}: none of this workspace's own targets supports `{verb}`. \
                 `struo query targets` shows what each target supports, \
                 `struo query target-kinds --query {verb}` lists kinds that may, \
                 and `struo {verb} --all` includes targets from dependencies",
            )
        }
        candidates => anyhow::bail!(
            "more than one target could be the one to {verb}; \
             pass `struo {verb} <target>` using one of: {list}, \
             or `struo {verb} --all` to build every {verb}-capable target in the graph",
            list = candidates.join(", "),
        ),
    }
}

/// Targetless selection leaves out targets this host cannot load while other
/// targets remain to build, so name each one it skipped. When nothing else
/// remains, selection keeps them so the build reports why they cannot load.
fn warn_unavailable_on_host(graph: &[struo_frontend::GraphTarget], verb: &str) {
    for target in graph.iter().filter(|target| {
        commands::query::unavailable_on_host(target)
            && target.verbs.iter().any(|declared| declared.name == verb)
    }) {
        eprintln!(
            "struo: warning: skipping `{}`, which cannot load on this host: {}; run `struo query validate-workspace` for details",
            target.label.id,
            target.diagnostics.iter().map(|diagnostic| diagnostic.code.as_str()).collect::<Vec<_>>().join(", "),
        );
    }
}

/// Selection produced for a verb's targetless fan-out.
struct WorkspaceOwnedSelection {
    /// Targets to fan out over. Empty when the heuristic anchored nothing.
    targets: Vec<String>,
    /// Resolver-kind targets that expose the verb at the kind level.
    /// The caller uses this to build an actionable error when `targets` is
    /// empty and more than one candidate exists (single-candidate graphs are
    /// promoted into `targets` here).
    resolver_candidates: Vec<String>,
}

/// Targets that count as workspace-owned for the given verb, plus any
/// resolver-kind candidates the caller can surface in an error.
///
/// Standalone seeds admitted by native discovery are workspace-owned directly.
/// For resolver-produced targets, ownership is still inferred from whether the
/// target's dependency chain reaches a resolver-declared anchor point. Anchor
/// points are the direct dependencies of every
/// resolver-kind root plus the entries the resolver lists under its
/// `_default_test_roots` attribute (filtered to ones that actually expose the
/// `test` verb, to reduce the risk of a vendored id sneaking through
/// the seed). Vendored packages typically do not depend on the workspace that
/// consumes them, so the walk terminates without a hit and they stay out. The
/// heuristic still leaks when an anchor id itself points at vendored code;
/// replacing it with a modeled origin marker is tracked as a follow-up.
///
/// The single-resolver fallback kicks in when primary selection finds nothing,
/// or when the resolver itself refuses to load: if exactly one
/// manifest-declared target is of a resolver kind whose schema exposes the
/// verb, that target is added to the selection. This preserves
/// the bare-native-project shape where the resolver itself is the buildable
/// thing. Multi-candidate graphs are returned via `resolver_candidates` for
/// the caller to render as an actionable error.
fn select_workspace_owned(
    workspace: &Path,
    verb: &str,
    resolved: &commands::graph::ResolvedConfiguration,
) -> Result<WorkspaceOwnedSelection> {
    let schemas = struo_frontend::target_kind_schemas_for_workspace(workspace)?;
    let resolver_kinds = schemas
        .iter()
        .filter(|schema| schema.expands_graph())
        .map(|schema| schema.kind.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let capable_resolver_kinds = schemas
        .iter()
        .filter(|schema| {
            schema.expands_graph() && schema.verbs.iter().any(|declared| declared.name == verb)
        })
        .map(|schema| schema.kind.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let eligible = |target: &struo_frontend::GraphTarget| {
        verb != "build"
            || target.attrs.get("_default_build") != Some(&struo_frontend::AttrValue::Bool(false))
    };
    let graph_result = resolved.load_graph_with_native_seeds(workspace);
    if let Ok((graph, native_seeds)) = graph_result.as_ref() {
        let mut selected = std::collections::BTreeSet::new();
        let has_verb = |target: &struo_frontend::GraphTarget| {
            target.verbs.iter().any(|declared| declared.name == verb)
        };
        let by_id = graph
            .iter()
            .map(|target| (target.label.id.as_str(), target))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut root_seed = graph
            .iter()
            .filter(|target| resolver_kinds.contains(&target.kind))
            .flat_map(|root| root.dependency_ids().map(String::as_str))
            .collect::<std::collections::BTreeSet<_>>();
        enrich_seed_with_declared_roots(graph, &resolver_kinds, &by_id, &mut root_seed);
        for target in graph.iter().filter(|target| {
            has_verb(target) && eligible(target) && !commands::query::unavailable_on_host(target)
        }) {
            let id = &target.label.id;
            if reaches_any_root(target, &by_id, &root_seed)
                || (native_seeds.contains(id) && !resolver_kinds.contains(&target.kind))
            {
                selected.insert(id.clone());
            }
        }
        if !selected.is_empty() {
            warn_unavailable_on_host(graph, verb);
            return Ok(WorkspaceOwnedSelection {
                targets: commands::query::without_incompatible(
                    graph,
                    selected.into_iter().collect(),
                ),
                resolver_candidates: Vec::new(),
            });
        }
    }
    let mut resolver_candidates = match graph_result.as_ref() {
        Ok((graph, _)) => graph
            .iter()
            .filter(|target| eligible(target))
            .filter(|target| capable_resolver_kinds.contains(&target.kind))
            .map(|target| target.label.id.clone())
            .collect::<Vec<_>>(),
        Err(_) => resolved
            .workspace_targets_recorded(workspace)?
            .0
            .iter()
            .filter(|target| capable_resolver_kinds.contains(&target.kind))
            .map(struo_frontend::Target::id)
            .collect::<Vec<_>>(),
    };
    resolver_candidates.sort();
    resolver_candidates.dedup();
    if resolver_candidates.is_empty() {
        graph_result.context("loading graph")?;
    }
    if resolver_candidates.len() == 1 {
        return Ok(WorkspaceOwnedSelection {
            targets: resolver_candidates,
            resolver_candidates: Vec::new(),
        });
    }
    Ok(WorkspaceOwnedSelection {
        targets: Vec::new(),
        resolver_candidates,
    })
}

/// Anchor workspace ownership at resolver-declared test roots and opt-in
/// products too. An opt-in product does not need to be a default build target
/// for its consumers to count as workspace-owned.
fn enrich_seed_with_declared_roots<'graph>(
    graph: &'graph [struo_frontend::GraphTarget],
    resolver_kinds: &std::collections::BTreeSet<String>,
    by_id: &std::collections::BTreeMap<&'graph str, &'graph struo_frontend::GraphTarget>,
    root_seed: &mut std::collections::BTreeSet<&'graph str>,
) {
    for root in graph
        .iter()
        .filter(|target| resolver_kinds.contains(&target.kind))
    {
        for (attribute, verb) in [
            ("_default_test_roots", "test"),
            ("_workspace_owned_roots", "build"),
        ] {
            let Some(struo_frontend::AttrValue::List(values)) = root.attrs.get(attribute) else {
                continue;
            };
            for value in values {
                let Some(name) = value.as_str() else {
                    continue;
                };
                let qualified = if root.label.package.is_empty() {
                    name.to_string()
                } else {
                    format!("{}/{}", root.label.package, name)
                };
                let Some(target) = by_id.get(qualified.as_str()) else {
                    continue;
                };
                if target.verbs.iter().any(|declared| declared.name == verb) {
                    root_seed.insert(target.label.id.as_str());
                }
            }
        }
    }
}

/// True when `target`'s transitive dependency chain reaches any id in `roots`.
///
/// `roots` is the set of direct dependencies of any resolver-kind target -- the
/// resolver's declared primary products for a native integration project. Test
/// bundles, macro plugins, and example executables sit alongside those products
/// in the same workspace and pull them in as deps, so a BFS from such a target
/// through its own `dependency_ids` hits a root and the target counts as owned.
/// Vendored packages never depend on the workspace that consumes them, so the
/// walk terminates without a hit and they stay out.
fn reaches_any_root(
    target: &struo_frontend::GraphTarget,
    by_id: &std::collections::BTreeMap<&str, &struo_frontend::GraphTarget>,
    roots: &std::collections::BTreeSet<&str>,
) -> bool {
    let mut pending = std::collections::VecDeque::from([target.label.id.as_str()]);
    let mut visited = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop_front() {
        if roots.contains(id) {
            return true;
        }
        if !visited.insert(id) {
            continue;
        }
        if let Some(node) = by_id.get(id) {
            pending.extend(node.dependency_ids().map(String::as_str));
        }
    }
    false
}

fn all_targets_with_verb(
    workspace: &Path,
    verb: &str,
    resolved: &commands::graph::ResolvedConfiguration,
) -> Result<Vec<String>> {
    let graph = resolved.load_graph(workspace).context("loading graph")?;
    let capable = |target: &&struo_frontend::GraphTarget| {
        target.verbs.iter().any(|declared| declared.name == verb)
    };
    let mut selected = graph
        .iter()
        .filter(capable)
        .filter(|target| !commands::query::unavailable_on_host(target))
        .map(|target| target.label.id.clone())
        .collect::<Vec<_>>();
    if selected.is_empty() {
        selected = graph
            .iter()
            .filter(capable)
            .map(|target| target.label.id.clone())
            .collect();
    } else {
        warn_unavailable_on_host(&graph, verb);
    }
    selected.sort();
    selected.dedup();
    Ok(commands::query::without_incompatible(&graph, selected))
}

fn resolve_target_arg(workspace: &Path, raw: &str) -> Result<String> {
    struo_frontend::normalize_cli_target(workspace, raw).context("resolving target argument")
}

#[cfg(test)]
mod tests;
