//! Host queries: platform, environment, commands, and files outside the workspace.

use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::dict::AllocDict;
use starlark::values::none::NoneType;
use starlark::values::Value;

use super::observation::{
    observe_host_path, observe_platform, observed_which, read_host_dir_names,
};
use super::toolchain_path::reject_toolchain_text;
use super::{
    cached_host_tree_digest, ensure_host_process_allowed, file_sha256_hex, git_checkouts,
    host_arch_str, host_os_str, inherited_environment_sha256, read_bounded_host_file,
    selected_execution_context, sha256_hex, EXECUTION_ROOT_MARKER,
};
use crate::analysis::action_history::make_history;
use crate::analysis::store::{
    analysis_active, observe, observe_unrecordable, with_store, Observation,
    HOST_COMMAND_OUTPUT_LIMIT,
};
use crate::analysis::values::{
    json_to_value, unpack_string_dict, unpack_string_list, value_to_json,
};

thread_local! {
    static LOCK_SCOPE: std::cell::RefCell<()> = const { std::cell::RefCell::new(()) };
}

pub(super) fn observed_file_sha256(path: &str) -> anyhow::Result<String> {
    observe_host_path(Path::new(path))?;
    let digest = with_store(|store| {
        let store = store.ok_or_else(|| anyhow!("host file digest called outside analysis"))?;
        store.host_cache.host_file_digest(Path::new(path), || {
            file_sha256_hex(Path::new(path)).with_context(|| format!("hashing host file `{path}`"))
        })
    })?;
    observe(Observation::FileDigest {
        path: path.to_string(),
        sha256: digest.clone(),
    });
    Ok(digest)
}

/// Digest of a runtime directory an isolated action mounts as it is. The
/// observation records the path with a trailing slash, which replay reads as
/// this digest scheme rather than the copied-tree one.
pub(super) fn observed_runtime_tree_sha256(path: &str) -> anyhow::Result<String> {
    let source = Path::new(path);
    anyhow::ensure!(
        source.is_absolute() && source.is_dir(),
        "host directory `{path}` must be an absolute directory path"
    );
    observe_host_path(source)?;
    let digest = with_store(|store| {
        let store = store.ok_or_else(|| anyhow!("host tree digest called outside analysis"))?;
        super::cached_runtime_tree_digest(&store.workspace_root, source)
    })
    .with_context(|| format!("hashing host directory `{path}`"))?;
    observe(Observation::TreeDigest {
        path: format!("{path}/"),
        sha256: digest.clone(),
    });
    Ok(digest)
}

#[starlark_module]
pub(super) fn host_globals(builder: &mut GlobalsBuilder) {
    #[allow(clippy::unnecessary_wraps)]
    fn execution_context<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
        Ok(selected_execution_context(eval))
    }

    /// Operating system and architecture of the machine that runs commands,
    /// spelled like `host_os()` and `host_arch()`, or `None` outside analysis
    /// and for a provider whose platform nothing declares.
    fn execution_platform<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
        if !analysis_active() {
            return Ok(Value::new_none());
        }
        let remote = with_store(|store| store.and_then(|store| store.execution.clone()));
        let (os, arch) = match remote {
            Some(remote)
                if struo_foundation::Executor::from_binding(&remote)?
                    != struo_foundation::Executor::Local =>
            {
                let platforms = struo_foundation::static_executor_limits(&remote)?.platforms;
                let Some(platform) = platforms.and_then(|platforms| platforms.into_iter().next())
                else {
                    return Ok(Value::new_none());
                };
                let arch = match platform.arch.as_str() {
                    "aarch64" => "arm64".to_owned(),
                    _ => platform.arch,
                };
                (platform.os, arch)
            }
            _ => {
                observe_platform();
                (host_os_str().to_owned(), host_arch_str().to_owned())
            }
        };
        Ok(json_to_value(
            eval.heap(),
            &serde_json::json!({"os": os, "arch": arch}),
        ))
    }

    #[allow(clippy::unnecessary_wraps)]
    fn analysis_warning(message: &str) -> anyhow::Result<NoneType> {
        if analysis_active() {
            eprintln!("warning: {message}");
        }
        Ok(NoneType)
    }

    #[allow(clippy::unnecessary_wraps)]
    fn action_history_key<'v>(
        namespace: Value<'v>,
        components: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        Ok(make_history(namespace, components, eval.heap()))
    }

    /// Host CPU architecture as a normalized string (e.g. `"arm64"`,
    /// `"x86_64"`). Schema parsing returns `""`.
    #[allow(clippy::unnecessary_wraps)]
    fn host_arch() -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        observe_platform();
        Ok(host_arch_str().to_string())
    }

    /// Host operating system as a normalized string (e.g. `"macos"`,
    /// `"linux"`). Schema parsing returns `""`.
    #[allow(clippy::unnecessary_wraps)]
    fn host_os() -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        observe_platform();
        Ok(host_os_str().to_string())
    }

    /// Read one host environment variable, preserving missing and empty values.
    #[allow(clippy::unnecessary_wraps)]
    fn host_env<'v>(
        name: &str,
        default: Option<Value<'v>>,
        #[starlark(require = named, default = false)] preserve_absence: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let default = default.unwrap_or_else(|| {
            if preserve_absence {
                Value::new_none()
            } else {
                eval.heap().alloc("")
            }
        });
        if !analysis_active() {
            return Ok(default);
        }
        let value = with_store(|store| -> Result<Option<String>> {
            let store = store.ok_or_else(|| anyhow!("host_env called outside analysis"))?;
            store.host_cache.env(name)
        })?;
        observe(Observation::Env {
            name: name.to_string(),
            value: value.clone(),
        });
        Ok(value.map_or(default, |value| eval.heap().alloc(value)))
    }

    fn host_env_snapshot<'v>(
        name: &str,
        #[starlark(require = named, default = false)] include_value: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        anyhow::ensure!(
            !name.is_empty() && !name.contains(['=', '\0']),
            "environment snapshot requires a nonempty variable name"
        );
        let raw = if analysis_active() {
            with_store(|store| {
                store
                    .context("host_env_snapshot called outside analysis")?
                    .host_cache
                    .raw_env(name)
            })?
        } else {
            None
        };
        let state = raw
            .as_ref()
            .map_or(struo_foundation::SourceState::Absent, |value| {
                struo_foundation::SourceState::of_bytes(value.as_encoded_bytes())
            });
        if analysis_active() {
            observe(Observation::EnvState {
                name: name.to_owned(),
                state,
            });
        }
        let value = if include_value {
            raw.as_ref().and_then(|value| value.to_str())
        } else {
            None
        };
        Ok(json_to_value(
            eval.heap(),
            &serde_json::json!({"state": state, "value": value}),
        ))
    }

    #[allow(clippy::unnecessary_wraps)]
    fn host_environment_sha256() -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        let sha256 = inherited_environment_sha256();
        observe(Observation::EnvironmentDigest {
            sha256: sha256.clone(),
        });
        Ok(sha256)
    }

    /// Active workspace root as an absolute path, spelled for command
    /// lines (without a Windows verbatim prefix). Schema parsing
    /// returns `""`.
    fn workspace_root() -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        with_store(|store| -> Result<String> {
            let store = store.ok_or_else(|| anyhow!("workspace_root called outside analysis"))?;
            Ok(struo_foundation::command_path(&store.workspace_root))
        })
    }

    /// Run a resolver callback exclusively with other resolvers using the same name
    /// in this workspace.
    fn host_with_lock<'v>(
        name: &str,
        callback: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        LOCK_SCOPE.with(|scope| {
            let _scope = scope.try_borrow_mut().map_err(|_| {
                starlark::Error::new_other(anyhow!("host_with_lock calls cannot be nested"))
            })?;
            let lock = (|| -> Result<std::fs::File> {
                let root = with_store(|store| {
                    store
                        .filter(|store| store.resolving_graph)
                        .map(|store| store.workspace_root.clone())
                })
                .context("host_with_lock is only available to graph resolvers")?;
                let directory = root.join(".struo/locks/analysis");
                std::fs::create_dir_all(&directory)?;
                let path = directory.join(sha256_hex(name.as_bytes()));
                let lock = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                    .with_context(|| format!("opening analysis lock `{}`", path.display()))?;
                lock.lock()
                    .with_context(|| format!("acquiring analysis lock `{}`", path.display()))?;
                Ok(lock)
            })()
            .map_err(starlark::Error::new_other)?;
            let result = eval.eval_function(callback, &[], &[]);
            drop(lock);
            result
        })
    }

    /// Convert a workspace-relative path into a stable command value
    /// that resolves against the actual local, sandbox, or remote
    /// execution root immediately before process launch.
    fn execution_path(path: &str) -> anyhow::Result<String> {
        let mut parts = Vec::new();
        for component in Path::new(path).components() {
            match component {
                Component::Normal(value) => parts.push(
                    value
                        .to_str()
                        .ok_or_else(|| anyhow!("execution_path contains non-UTF-8 text"))?,
                ),
                Component::CurDir => {}
                Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                    return Err(anyhow!(
                        "execution_path must stay inside the workspace, got `{path}`"
                    ));
                }
            }
        }
        let normalized = parts.join("/");
        Ok(if normalized.is_empty() {
            EXECUTION_ROOT_MARKER.to_string()
        } else {
            format!("{EXECUTION_ROOT_MARKER}/{normalized}")
        })
    }

    /// The `PATH` or `HOME` of whoever runs the command, resolved immediately
    /// before process launch so its value stays out of the action key.
    fn execution_env(name: &str) -> anyhow::Result<String> {
        match name {
            "PATH" => Ok(struo_foundation::PATH_MARKER.to_string()),
            "HOME" => Ok(struo_foundation::HOME_MARKER.to_string()),
            _ => Err(anyhow!(
                "execution_env accepts `PATH` or `HOME`, got `{name}`"
            )),
        }
    }

    /// Spell the directories in a tool's path that differ between users,
    /// such as the home directory, with markers that resolve immediately
    /// before process launch, so the action key is the same for all of them.
    /// The key must identify the tool in another way, such as its version or
    /// content digest.
    #[allow(clippy::unnecessary_wraps)]
    fn portable_tool_path(path: &str) -> anyhow::Result<String> {
        let portable = struo_foundation::portable_tool_value(path);
        if portable != path {
            let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            observe(Observation::Env {
                name: name.to_string(),
                value: std::env::var(name).ok(),
            });
        }
        Ok(portable)
    }

    /// Bind a host executable to an explicitly resolved prepared-worker tool.
    fn execution_tool<'v>(
        path: &str,
        resolve: Value<'v>,
        suffix: Option<&str>,
    ) -> anyhow::Result<String> {
        let pooled = with_store(|store| {
            store
                .and_then(|store| store.execution.as_ref())
                .is_some_and(|execution| execution.properties.contains_key("worker_pool"))
        });
        if !pooled {
            return Ok(path.to_string());
        }
        let tool = struo_foundation::execution_tool::ExecutionTool {
            path: path.to_string(),
            resolve: unpack_string_list(resolve, "resolve")?,
            suffix: suffix.unwrap_or("").to_string(),
            sha256: observed_file_sha256(path)?,
        };
        let marker = tool.marker();
        struo_foundation::execution_tool::ExecutionTool::find(&marker)
            .map_err(|message| anyhow!(message))?;
        Ok(marker)
    }

    /// Find `name` on `PATH` and return its absolute path. Fails if
    /// the binary is not found. Schema parsing returns `""`.
    fn host_which(name: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        let resolved = observed_which(name, "host_which")?;
        resolved.ok_or_else(|| anyhow!("`{name}` not found on PATH"))
    }

    /// Like `host_which` but returns `""` when `name` is not on PATH
    /// instead of failing. Lets rules probe for an optional tool without
    /// a host shell. Schema parsing returns `""`.
    fn host_which_optional(name: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        Ok(observed_which(name, "host_which_optional")?.unwrap_or_default())
    }

    fn host_path_executable(name: &str, cwd: Option<&str>) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        anyhow::ensure!(
            cfg!(unix),
            "host_path_executable requires POSIX executable access"
        );
        let mut components = Path::new(name).components();
        anyhow::ensure!(
            matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none(),
            "host_path_executable requires a bare file name"
        );
        let cwd = cwd.map_or_else(
            || with_store(|store| store.unwrap().workspace_root.clone()),
            PathBuf::from,
        );
        anyhow::ensure!(
            cwd.is_absolute() && cwd.is_dir(),
            "host_path_executable cwd must name an absolute directory"
        );
        let resolved = crate::analysis::store::which_on_path(name, Some(&cwd));
        if let Some(path) = &resolved {
            observe_host_path(&cwd.join(path))?;
        }
        let resolved = resolved
            .map(|path| {
                path.to_str()
                    .map(str::to_owned)
                    .context("host_path_executable requires UTF-8 candidate paths")
            })
            .transpose()?;
        observe(Observation::PathExecutable {
            name: name.into(),
            cwd: cwd
                .to_str()
                .context("host_path_executable requires a UTF-8 cwd")?
                .into(),
            resolved: resolved.clone(),
        });
        Ok(resolved.unwrap_or_default())
    }

    /// Run `argv[0]` with `argv[1..]` as arguments and return its
    /// stdout as a string. Fails if the process exits non-zero;
    /// includes stderr in the error message. Optional `env` is a
    /// `dict<string, string>` of environment variables overlaid on the
    /// host process env. Both `argv` and `env` participate in the
    /// cache key, so a different `DEVELOPER_DIR` resolves to a
    /// different cached result. When set, `cwd` must be absolute.
    ///
    /// The captured output is capped at the default analysis limit. Pass
    /// `max_output_bytes` to raise that bound for a command whose answer is
    /// inherently large, such as a build system's action graph. The bound is
    /// part of the recorded observation, so a later validation re-runs the
    /// command under the same bound.
    /// Schema parsing returns `""`.
    #[allow(clippy::too_many_arguments)]
    fn host_command<'v>(
        argv: Value<'v>,
        env: Option<Value<'v>>,
        cwd: Option<&str>,
        merge_stderr: Option<bool>,
        check: Option<bool>,
        max_output_bytes: Option<Value<'v>>,
        #[starlark(require = named, default = false)] read_only_workspace: bool,
        #[starlark(require = named, default = false)] allow_network_bind: bool,
        #[starlark(require = named)] files: Option<Value<'v>>,
    ) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        ensure_host_process_allowed()?;
        anyhow::ensure!(
            !allow_network_bind || read_only_workspace,
            "allow_network_bind requires read_only_workspace"
        );
        let argv = unpack_string_list(argv, "argv")?;
        let files = files
            .map(|value| unpack_string_dict(value, "files"))
            .transpose()?
            .unwrap_or_default();
        reject_toolchain_text(
            "host_command",
            argv.iter()
                .chain(files.keys())
                .chain(files.values())
                .map(String::as_str)
                .chain(cwd),
        )?;
        anyhow::ensure!(
            !read_only_workspace || files.is_empty(),
            "files are not supported with read_only_workspace"
        );
        let env = env
            .map(|value| unpack_string_dict(value, "env"))
            .transpose()?
            .unwrap_or_default();
        reject_toolchain_text("host_command env", env.values().map(String::as_str))?;
        let merge_stderr = merge_stderr.unwrap_or(false);
        anyhow::ensure!(
            read_only_workspace
                || !argv
                    .iter()
                    .chain(env.keys())
                    .chain(env.values())
                    .map(String::as_str)
                    .chain(cwd)
                    .any(|value| value.contains("{{struo.private_root}}")),
            "private paths require read_only_workspace"
        );
        let check = check.unwrap_or(true);
        let max_output_bytes = match max_output_bytes {
            None => HOST_COMMAND_OUTPUT_LIMIT,
            Some(value) => {
                let bytes = value.unpack_i32().ok_or_else(|| {
                    anyhow!(
                        "expected `max_output_bytes` to be an integer, got `{}`",
                        value.get_type()
                    )
                })?;
                u64::try_from(bytes)
                    .map_err(|_| anyhow!("expected `max_output_bytes` to be positive"))?
            }
        };
        if read_only_workspace {
            let program = argv
                .first()
                .context("host_command requires a non-empty argv")?;
            anyhow::ensure!(Path::new(program).is_absolute(), "confined host_command requires an absolute executable path; resolve it with host_which");
            let workspace = with_store(|store| store.unwrap().workspace_root.clone());
            let cwd = cwd.map_or_else(|| workspace.clone(), PathBuf::from);
            let started = std::time::SystemTime::now();
            let output = std::thread::scope(|scope| {
                scope
                    .spawn(|| -> Result<(std::process::Output, Option<Vec<struo_foundation::TrackedAccess>>)> {
                        let runtime = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()?;
                        let (output, reads) = runtime.block_on(struo_foundation::track_reads(
                            struo_foundation::capture_read_only_command(
                                &argv,
                                &env,
                                &workspace,
                                &cwd,
                                300_000,
                                max_output_bytes,
                                allow_network_bind,
                            ),
                        ));
                        Ok((output?, reads))
                    })
                    .join()
                    .map_err(|_| anyhow!("confined host_command worker panicked"))?
            })?;
            let (output, reads) = output;
            // The command sees only the environment it was given, so what it
            // answered follows from the paths it read. Each is recorded as
            // the host has it now, and a later check asks about each again.
            let state = workspace.join(".struo");
            match reads.and_then(|reads| {
                super::tracked_read_observations(&reads, &[], started, |path| {
                    path.starts_with(&state)
                })
            }) {
                Some(observations) => {
                    for observation in observations.entries() {
                        observe(observation.clone());
                    }
                }
                None => observe_unrecordable(),
            }
            if check && !output.status.success() {
                anyhow::bail!(
                    "confined host_command exited with {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            let mut stdout = String::from_utf8(output.stdout).context("non-UTF-8 stdout")?;
            if merge_stderr {
                anyhow::ensure!(
                    stdout.len() as u64 + output.stderr.len() as u64 <= max_output_bytes,
                    "host command output exceeds the analysis limit"
                );
                stdout.push_str(&String::from_utf8(output.stderr).context("non-UTF-8 stderr")?);
            }
            return Ok(stdout);
        }
        let output = with_store(|store| -> Result<String> {
            let store = store.ok_or_else(|| anyhow!("host_command called outside analysis"))?;
            if let Some(cwd) = cwd {
                if !Path::new(cwd).is_absolute() {
                    return Err(anyhow!("host_command cwd must be absolute, got `{cwd}`"));
                }
            }
            store.host_cache.command_with_files(
                &argv,
                &env,
                cwd.map(Path::new),
                merge_stderr,
                check,
                max_output_bytes,
                &files,
            )
        })?;
        // The output digest rather than the output: a discovery command's
        // answer can be megabytes, and replay only needs to know whether the
        // answer is the same one.
        let program = argv.first().and_then(|program| {
            with_store(|store| store.and_then(|store| store.host_cache.program_identity(program)))
        });
        observe(Observation::Command {
            argv,
            env,
            files,
            cwd: cwd.map(ToOwned::to_owned),
            merge_stderr,
            check,
            output_sha256: sha256_hex(output.as_bytes()),
            program,
            max_output_bytes: (max_output_bytes != HOST_COMMAND_OUTPUT_LIMIT)
                .then_some(max_output_bytes),
        });
        Ok(output)
    }

    fn host_git_checkout(
        url: &str,
        revision: &str,
        path: &str,
        cache_root: &str,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        git_checkouts(
            &[crate::analysis::repository::Checkout {
                url: url.into(),
                revision: revision.into(),
                path: path.into(),
            }],
            cache_root,
        )?;
        Ok(NoneType)
    }

    fn host_git_checkouts(repositories: Value<'_>, cache_root: &str) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let repositories: Vec<crate::analysis::repository::Checkout> =
            serde_json::from_value(value_to_json(repositories))
                .context("host_git_checkouts expects a list of {url, revision, path} records")?;
        git_checkouts(&repositories, cache_root)?;
        Ok(NoneType)
    }

    #[allow(clippy::too_many_arguments)]
    fn host_cached_command<'v>(
        argv: Value<'v>,
        inputs: Value<'v>,
        env: Option<Value<'v>>,
        cwd: Option<&str>,
        check: Option<bool>,
        identity: Option<&str>,
        #[starlark(require = named)] files: Option<Value<'v>>,
        #[starlark(require = named)] merge_stderr: Option<bool>,
    ) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        ensure_host_process_allowed()?;
        let argv = unpack_string_list(argv, "argv")?;
        let inputs = unpack_string_list(inputs, "inputs")?;
        let files = files
            .map(|value| unpack_string_dict(value, "files"))
            .transpose()?
            .unwrap_or_default();
        super::command_files::validate(&files)?;
        let env = env
            .map(|value| unpack_string_dict(value, "env"))
            .transpose()?
            .unwrap_or_default();
        reject_toolchain_text(
            "host_cached_command",
            argv.iter()
                .chain(&inputs)
                .chain(files.keys())
                .chain(files.values())
                .chain(env.values())
                .map(String::as_str)
                .chain(cwd),
        )?;
        let merge_stderr = merge_stderr.unwrap_or(false);
        let check = check.unwrap_or(true);
        if cwd.is_some_and(|path| !Path::new(path).is_absolute()) {
            anyhow::bail!("host_cached_command cwd must be absolute");
        }
        let cwd = cwd.map_or_else(
            || with_store(|store| store.unwrap().workspace_root.clone()),
            PathBuf::from,
        );
        let program = argv
            .first()
            .context("host_cached_command requires a non-empty argv")?;
        let resolved = observed_which(program, "host_cached_command")?
            .context("host_cached_command executable not found")?;
        let mut resolved_argv = argv.clone();
        resolved_argv[0].clone_from(&resolved);
        let executable = crate::analysis::store::executable_access(Path::new(&resolved));
        observe(Observation::ExecutableAccess {
            path: resolved.clone(),
            allowed: executable,
        });
        anyhow::ensure!(executable, "host_cached_command executable access denied");
        if !cfg!(unix) {
            observe_unrecordable();
            return with_store(|store| {
                let store = store.context("host_cached_command called outside analysis")?;
                super::command_files::with_files(&files, &resolved_argv, &env, |argv, env| {
                    store.host_cache.run_command(
                        argv,
                        env,
                        Some(&cwd),
                        merge_stderr,
                        check,
                        HOST_COMMAND_OUTPUT_LIMIT,
                    )
                })
                .map(|(output, _)| output)
            });
        }
        let answer = with_store(|store| {
            let store = store.context("host_cached_command called outside analysis")?;
            super::cached_command::CachedCommand {
                argv: &argv,
                program: &resolved,
                inputs: &inputs,
                env: &env,
                files: &files,
                cwd: &cwd,
                merge_stderr,
                check,
                identity,
            }
            .answer(&store.host_cache, &store.workspace_root)
        })?;
        let success = answer.success;
        for observation in answer.inputs {
            observe(observation);
        }
        if success {
            observe(Observation::CachedCommand {
                output_sha256: sha256_hex(answer.output.as_bytes()),
                environment_sha256: answer.environment_sha256,
                argv,
                program: resolved,
                inputs,
                env,
                files,
                cwd: cwd.to_string_lossy().into_owned(),
                merge_stderr,
                check,
                identity: identity.map(ToOwned::to_owned),
            });
        } else {
            observe_unrecordable();
        }
        Ok(answer.output)
    }

    fn host_file_mode(path: &str) -> anyhow::Result<i64> {
        if !analysis_active() {
            return Ok(0);
        }
        anyhow::ensure!(cfg!(unix), "host_file_mode requires POSIX permissions");
        observe_host_path(Path::new(path))?;
        let metadata = std::fs::metadata(path)?;
        anyhow::ensure!(metadata.is_file(), "host_file_mode requires a regular file");
        let mode = struo_host_tree::host_file_mode(&metadata);
        observe(Observation::FileMode {
            path: path.to_owned(),
            mode,
        });
        Ok(i64::from(mode & 0o7777))
    }

    fn host_path_mode(path: &str) -> anyhow::Result<i64> {
        if !analysis_active() {
            return Ok(0);
        }
        anyhow::ensure!(cfg!(unix), "host_path_mode requires POSIX permissions");
        observe_host_path(Path::new(path))?;
        let metadata = std::fs::metadata(path)?;
        anyhow::ensure!(
            metadata.is_file() || metadata.is_dir(),
            "host_path_mode requires a regular file or directory"
        );
        let mode = struo_host_tree::host_file_mode(&metadata);
        observe(Observation::PathMode {
            path: path.into(),
            mode,
            directory: metadata.is_dir(),
        });
        Ok(i64::from(mode & 0o7777))
    }

    /// Return the SHA-256 digest of one host file as lowercase hex.
    /// This is for host-specific tool or signing inputs that cannot be
    /// declared as workspace action inputs.
    fn host_file_sha256(path: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        observed_file_sha256(path)
    }

    /// Return the size in bytes of one host file. This lets a deferred
    /// planner describe a produced artifact, such as an archive layer, without
    /// reading it into memory.
    fn host_file_size(path: &str) -> anyhow::Result<i64> {
        if !analysis_active() {
            return Ok(0);
        }
        observe_host_path(Path::new(path))?;
        let bytes = std::fs::metadata(path)
            .with_context(|| format!("reading the size of host file `{path}`"))?
            .len();
        let bytes = i64::try_from(bytes).context("host file is larger than the supported size")?;
        observe(Observation::FileSize {
            path: path.to_string(),
            bytes,
        });
        Ok(bytes)
    }

    /// Return where a host symbolic link points, exactly as written, or an
    /// empty string when the path is not a symbolic link. A target kind uses
    /// it to declare the files a linked input depends on.
    fn host_symlink_target(path: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        observe_host_path(Path::new(path))?;
        let target = match std::fs::read_link(path) {
            Ok(target) => target
                .into_os_string()
                .into_string()
                .map_err(|_| anyhow!("host symbolic link `{path}` has a non-UTF-8 target"))?,
            Err(_) => String::new(),
        };
        observe(Observation::SymlinkTarget {
            path: path.to_string(),
            target: target.clone(),
        });
        Ok(target)
    }

    #[allow(clippy::unnecessary_wraps)]
    fn content_sha256(text: &str) -> anyhow::Result<String> {
        Ok(sha256_hex(text.as_bytes()))
    }

    fn host_tree_sha256(path: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        reject_toolchain_text("host_tree_sha256", [path])?;
        let source = Path::new(path);
        if !source.is_absolute() || !source.is_dir() {
            anyhow::bail!("host_tree_sha256 requires an absolute directory path");
        }
        let digest = with_store(|store| -> anyhow::Result<String> {
            let store = store.context("host_tree_sha256 called outside analysis")?;
            cached_host_tree_digest(&store.host_cache, &store.workspace_root, source)
        })?;
        observe(Observation::TreeDigest {
            path: path.to_string(),
            sha256: digest.clone(),
        });
        Ok(digest)
    }

    /// Return whether one host path currently exists as a file.
    fn host_file_exists(
        path: &str,
        #[starlark(require = named)] no_follow: Option<bool>,
    ) -> anyhow::Result<bool> {
        if !analysis_active() {
            return Ok(false);
        }
        observe_host_path(Path::new(path))?;
        let no_follow = no_follow.unwrap_or(false);
        let exists = super::observation::host_is_file(path, no_follow);
        observe(Observation::FileExists {
            path: path.to_string(),
            exists,
            no_follow,
        });
        Ok(exists)
    }

    /// Return whether one host path currently exists as a directory.
    fn host_directory_exists(
        path: &str,
        #[starlark(require = named, default = false)] no_follow: bool,
    ) -> anyhow::Result<bool> {
        if !analysis_active() {
            return Ok(false);
        }
        observe_host_path(Path::new(path))?;
        let exists = super::observation::host_is_directory(path, no_follow);
        observe(Observation::DirectoryExists {
            path: path.to_string(),
            exists,
            no_follow,
        });
        Ok(exists)
    }

    /// Return whether one host path currently exists, including directories
    /// and symbolic links. Use this when a resolver needs to probe a source
    /// tree rather than read a regular file.
    fn host_path_exists(path: &str) -> anyhow::Result<bool> {
        if !analysis_active() {
            return Ok(false);
        }
        observe_host_path(Path::new(path))?;
        let exists = Path::new(path).exists();
        observe(Observation::PathExists {
            path: path.to_string(),
            exists,
        });
        Ok(exists)
    }

    fn host_path_canonicalize(path: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        let source = Path::new(path);
        anyhow::ensure!(
            source.is_absolute(),
            "host_path_canonicalize requires an absolute path"
        );
        observe_host_path(source)?;
        let resolved = source
            .canonicalize()
            .with_context(|| format!("canonicalizing host path `{path}`"))?
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow!("canonical host path `{path}` is not UTF-8"))?;
        observe_host_path(Path::new(&resolved))?;
        observe(Observation::CanonicalPath {
            path: path.to_owned(),
            resolved: resolved.clone(),
        });
        Ok(resolved)
    }

    /// Return whether one existing host path resolves within another existing
    /// host path. Symbolic links are resolved before containment is checked.
    fn host_path_is_within(path: &str, root: &str) -> anyhow::Result<bool> {
        if !analysis_active() {
            return Ok(false);
        }
        let path = Path::new(path);
        let root = Path::new(root);
        observe_host_path(path)?;
        observe_host_path(root)?;
        let canonical_path = std::fs::canonicalize(path)
            .with_context(|| format!("canonicalizing host path `{}`", path.display()))?;
        let canonical_root = std::fs::canonicalize(root)
            .with_context(|| format!("canonicalizing host root `{}`", root.display()))?;
        // Both sides are resolved through their symlinks, so the answer follows
        // from where those links point and not only from the two strings.
        let within = canonical_path.starts_with(canonical_root);
        observe(Observation::PathWithin {
            path: path.to_string_lossy().into_owned(),
            root: root.to_string_lossy().into_owned(),
            within,
        });
        Ok(within)
    }

    /// Read one host file as UTF-8 text.
    fn host_file_read<'v>(
        path: &str,
        #[starlark(require = named, default = false)] capture_errors: bool,
        #[starlark(require = named, default = false)] optional: bool,
        #[starlark(require = named)] max_bytes: Option<i32>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let max_bytes = max_bytes
            .map(u64::try_from)
            .transpose()
            .context("host_file_read max_bytes must be non-negative")?;
        let bytes = if analysis_active() {
            observe_host_path(Path::new(path))?;
            let bytes = match read_bounded_host_file(path, max_bytes) {
                Ok(bytes) => bytes,
                Err(_) if optional => {
                    observe_unrecordable();
                    return Ok(if capture_errors {
                        json_to_value(
                            eval.heap(),
                            &serde_json::json!({"value": null, "error": "could not read bounded host file"}),
                        )
                    } else {
                        Value::new_none()
                    });
                }
                Err(error) => return Err(error),
            };
            observe(Observation::FileText {
                path: path.to_string(),
                sha256: sha256_hex(&bytes),
            });
            bytes
        } else {
            Vec::new()
        };
        let text = String::from_utf8(bytes)
            .with_context(|| format!("host file `{path}` is not UTF-8 text"));
        if !capture_errors {
            return Ok(eval.heap().alloc(text?));
        }
        let envelope = match text {
            Ok(value) => serde_json::json!({"value": value, "error": null}),
            Err(error) => serde_json::json!({"value": null, "error": error.to_string()}),
        };
        Ok(json_to_value(eval.heap(), &envelope))
    }

    /// Read the encapsulated content of one host CMS `SignedData` file, such
    /// as a signed configuration document, as UTF-8 text. The signature is
    /// not verified.
    fn host_file_cms_content(path: &str) -> anyhow::Result<String> {
        if !analysis_active() {
            return Ok(String::new());
        }
        observe_host_path(Path::new(path))?;
        let bytes = read_bounded_host_file(path, None)?;
        observe(Observation::FileText {
            path: path.to_string(),
            sha256: sha256_hex(&bytes),
        });
        let content = crate::analysis::property_list::cms_signed_content(&bytes)
            .with_context(|| format!("reading CMS content of host file `{path}`"))?;
        String::from_utf8(content)
            .with_context(|| format!("CMS content of host file `{path}` is not UTF-8 text"))
    }

    /// Return whether one host file contains `needle` as text.
    fn host_file_contains(path: &str, needle: &str) -> anyhow::Result<bool> {
        if !analysis_active() {
            return Ok(false);
        }
        observe_host_path(Path::new(path))?;
        let found = if needle.is_empty() {
            true
        } else {
            let content = read_bounded_host_file(path, None)?;
            content
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        };
        observe(Observation::FileContains {
            path: path.to_string(),
            needle: needle.to_string(),
            found,
        });
        Ok(found)
    }

    /// Return the sorted entry names of host directory `path`. Missing or
    /// non-directory paths (and schema parsing) return an empty list.
    /// Names are bare file names, letting rules enumerate host toolchains
    /// (for example SDK version directories) without a host shell.
    /// `exclude` names entries the caller ignores: they are left out of the
    /// result and of the recorded answer, so one appearing later does not
    /// invalidate it.
    fn host_read_dir<'v>(
        path: &str,
        #[starlark(require = named)] exclude: Option<Value<'v>>,
        #[starlark(require = named)] max_entries: Option<i32>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let heap = eval.heap();
        let max_entries = max_entries
            .map(usize::try_from)
            .transpose()
            .context("host_read_dir max_entries must be non-negative")?;
        if !analysis_active() {
            return Ok(if max_entries.is_some() {
                heap.alloc(AllocDict([
                    ("entries", heap.alloc(Vec::<String>::new())),
                    ("complete", Value::new_bool(true)),
                ]))
            } else {
                heap.alloc(Vec::<String>::new())
            });
        }
        reject_toolchain_text("host_read_dir", [path])?;
        let excluded = exclude
            .map(|value| unpack_string_list(value, "exclude"))
            .transpose()?
            .unwrap_or_default();
        let (mut names, complete) = read_host_dir_names(path, max_entries);
        if !complete {
            observe_unrecordable();
        }
        names.retain(|name| !excluded.contains(name));
        observe(Observation::ReadDir {
            path: path.to_string(),
            names: names.clone(),
            excluded,
            max_entries,
        });
        Ok(if max_entries.is_some() {
            heap.alloc(AllocDict([
                ("entries", heap.alloc(names)),
                ("complete", Value::new_bool(complete)),
            ]))
        } else {
            heap.alloc(names)
        })
    }
}
