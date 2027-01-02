//! Action declaration: outputs, deferred expansions, command lines, and `run_action`.

use std::collections::BTreeMap;

use anyhow::{anyhow, Context};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::dict::{AllocDict, DictRef};
use starlark::values::list::ListRef;
use starlark::values::none::NoneType;
use starlark::values::Value;

use super::{
    apply_arg_format, unpack_action_argv, unpack_cmd_args_arg_file, unpack_i32_list,
    unpack_resources, validate_declared_arg_file_args, validate_network, validate_sandbox,
    CMD_ARGS_MARKER,
};
use crate::analysis::action_history::unpack_history;
use crate::analysis::presentation::{record_action, unpack_presentation, unpack_source_files};
use crate::analysis::store::{
    with_store_mut, DeclaredAction, DeclaredActionOperation, DeclaredInputDiscovery,
    DeclaredReadyOutput,
};
use crate::analysis::transitive_set;
use crate::analysis::values::unpack_string_list;

#[starlark_module]
pub(super) fn action_globals(builder: &mut GlobalsBuilder) {
    /// A set of strings built from this target's `direct` items and the
    /// `transitive` sets of its dependencies, in time proportional to its own
    /// items. Entries of `transitive` may be sets, lists of strings, or `None`.
    /// Flatten it with `.to_list()`, or pass it to `run_action(inputs = ...)`
    /// or `cmd_args`, which retain shared references until consumed.
    fn transitive_set<'v>(
        #[starlark(require = named)] direct: Option<Value<'v>>,
        #[starlark(require = named)] transitive: Option<Value<'v>>,
    ) -> anyhow::Result<transitive_set::TransitiveSet> {
        transitive_set::build(direct, transitive)
    }

    /// Reserve a workspace-relative output path under the active
    /// target's build directory and return it. Outside analysis this
    /// returns the bare name.
    fn declare_output(name: &str) -> anyhow::Result<String> {
        with_store_mut(|store| match store {
            Some(store) => {
                let path = format!("{}/{}", store.build_dir, name);
                store.declared_outputs.push(path.clone());
                Ok(path)
            }
            None => Ok(name.to_string()),
        })
    }

    fn expand_actions<'v>(
        implementation: &str,
        inputs: Value<'v>,
        outputs: Value<'v>,
        args: Value<'v>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] read_artifacts: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let presentation = unpack_presentation(presentation);
        let inputs = unpack_string_list(inputs, "inputs")?;
        let outputs = unpack_string_list(outputs, "outputs")?;
        let mut artifact_limits = BTreeMap::new();
        if let Some(value) = read_artifacts {
            let entries = DictRef::from_value(value).context("read_artifacts must be a dict")?;
            anyhow::ensure!(
                entries.len() <= 64,
                "read_artifacts accepts at most 64 paths"
            );
            for (key, value) in entries.iter() {
                let path = key
                    .unpack_str()
                    .context("read_artifacts paths must be strings")?;
                anyhow::ensure!(
                    inputs.iter().any(|input| input == path),
                    "read_artifacts path `{path}` must be a declared input"
                );
                let limit = value
                    .unpack_i32()
                    .filter(|limit| *limit > 0)
                    .context("read_artifacts limits must be positive integers")?
                    .unsigned_abs();
                artifact_limits.insert(path.to_owned(), limit);
            }
            crate::analysis::store::validate_artifact_limits(&artifact_limits)?;
        }
        let args = args
            .to_json_value()
            .context("action planner arguments must be serializable data")?;
        if implementation.is_empty() {
            anyhow::bail!("expand_actions requires an implementation function name");
        }
        let location = eval.call_stack_top_location();
        let path = location
            .as_ref()
            .map_or("", |location| location.file.filename());
        let callback = crate::modules::local_callback(path, implementation)?;
        with_store_mut(|store| {
            if let Some(store) = store {
                store.actions.push(DeclaredAction {
                    input_discovery: None,
                    ready_outputs: Vec::new(),
                    presentation,
                    history: None,
                    local_state: None,
                    resources: struo_foundation::ResourceRequest::default(),
                    operation: Some(DeclaredActionOperation::ExpandActions {
                        implementation: callback,
                        args,
                        build_dir: store.build_dir.clone(),
                        read_artifacts: artifact_limits,
                    }),
                    argv: Vec::new().into(),
                    arg_files: Vec::new(),
                    inputs: inputs.into(),
                    outputs,
                    stdout: None,
                    stderr: None,
                    clean_paths: Vec::new(),
                    create_dirs: Vec::new(),
                    cwd: None,
                    env: BTreeMap::new(),
                    secrets: crate::analysis::ActionSecrets::default(),
                    sandbox: None,
                    network: None,
                    timeout_ms: None,
                    success_exit_codes: vec![0],
                    cacheable: true,
                    inherit_parent_env: false,
                    depends_on_prior_actions: true,
                    intermediate: false,
                    private_artifact_outputs: false,
                    read_only_outputs: false,
                    track_reads: false,
                    machine: None,
                    untracked_entries: Vec::new(),
                    rewritten_inputs: Vec::new(),
                    toolchain_identity: None,
                    toolchain: None,
                    identifier: Some(format!("expand_actions:{implementation}")),
                    display_name: None,
                    source_files: Vec::new(),
                });
            }
        });
        Ok(NoneType)
    }

    /// Build a structured command-line fragment. `args` is a transitive set
    /// or a list of strings and transitive sets. `format` rewrites each item,
    /// replacing its one `{}` with the item, and `before_each` adds a separate
    /// argument before each item. When `use_arg_file` is set, it must be a
    /// dict with `path` plus optional `format` and `arg_format`. The supported
    /// format is `"line-delimited"`.
    fn cmd_args<'v>(
        args: Value<'v>,
        use_arg_file: Option<Value<'v>>,
        #[starlark(require = named)] format: Option<String>,
        #[starlark(require = named)] before_each: Option<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let declared =
            crate::analysis::DeclaredArgs::unpack(args, format.clone(), before_each.clone())?;
        let arg_file = match use_arg_file {
            Some(value) => unpack_cmd_args_arg_file(value)?,
            None => None,
        };
        if let Some(arg_file) = &arg_file {
            validate_declared_arg_file_args(arg_file.format, &declared, &arg_file.path)?;
            apply_arg_format(&arg_file.arg_format, &arg_file.path)?;
        }
        let heap = eval.heap();
        let args = ListRef::from_value(args)
            .map_or(args, |list| heap.alloc(list.iter().collect::<Vec<_>>()));
        let mut pairs = vec![
            (CMD_ARGS_MARKER.to_string(), Value::new_bool(true)),
            ("args".to_string(), args),
        ];
        if let Some(format) = format {
            pairs.push(("format".to_string(), heap.alloc(format)));
        }
        if let Some(before_each) = before_each {
            pairs.push(("before_each".to_string(), heap.alloc(before_each)));
        }
        if let Some(arg_file) = arg_file {
            pairs.extend([
                ("arg_file_path".to_string(), heap.alloc(arg_file.path)),
                (
                    "arg_file_format".to_string(),
                    heap.alloc(arg_file.format.as_str().to_string()),
                ),
                ("arg_format".to_string(), heap.alloc(arg_file.arg_format)),
            ]);
        }
        Ok(heap.alloc(AllocDict(pairs)))
    }

    /// Record one command action declaration. Argument shape:
    /// `argv`: list of strings and `cmd_args` values; `inputs`: list
    /// of workspace-relative source paths to hash into the input
    /// digest; `outputs`: list of workspace-relative paths the action
    /// produces; `clean_paths`: optional list of workspace paths to
    /// remove before a fresh command execution; `create_dirs`: optional
    /// list of workspace directories to create before a fresh command
    /// execution; `cwd`: optional workspace-relative directory to run
    /// the command in, defaulting to the workspace root; `env`: optional
    /// string->string dict; `cacheable`: optional bool, default true;
    /// `inherit_parent_env`: optional bool for unsandboxed local run actions,
    /// default false; cacheable actions hash the effective environment;
    /// `sandbox`: optional local filesystem sandbox policy, `"off"`,
    /// `"inputs"`, or `"copied-inputs"`; the copied mode materializes
    /// private input copies for tools that cannot consume links;
    /// `success_exit_codes`: optional integer list, default `[0]`, whose
    /// members mean the command completed and its outputs are valid;
    /// `toolchain_identity`: optional string folded into the input
    /// digest; `identifier`: optional label for diagnostics;
    /// `intermediate`: optional bool, default false, for outputs only later
    /// actions of the same target read, so a cache hit doesn't restore them
    /// to disk unless one of those actions has to run, and an uncacheable
    /// sandboxed run records directories as fingerprints, not cache contents;
    /// `read_only_outputs`: optional bool, default false, a promise that
    /// nothing writes into the outputs after the action finishes, so Struo may
    /// hard link identical files among such outputs to one copy;
    /// `input_discovery`: optional dict with `depfile`, a path the command
    /// writes in Make dependency syntax naming the files it read, which Struo
    /// removes before the command runs and does not cache, `record`,
    /// a path Struo writes and caches as an extra output, and `candidates`, inputs that leave the cache
    /// key when the command runs locally without a sandbox. A cached result
    /// is then reused only while every workspace file the depfile named, or
    /// every candidate when the command wrote none, is unchanged.
    /// `track_reads`: optional bool for `"read-only-workspace"` commands; on
    /// hosts that trace such commands completely, every path the command
    /// reads, probes, lists, or executes becomes replay evidence.
    /// `untracked_entries`: optional entry names, with `track_reads`, that the
    /// command's answer does not depend on; directory listings in its record
    /// leave them out.
    /// `rewritten_inputs`: optional list of entries of `inputs` that the
    /// command itself changes, so a change to them while it runs does not keep
    /// the result out of the cache.
    /// `machine`: optional dict that runs an uncacheable command on a virtual
    /// machine later commands share: `name`, `image` to start it, `disk_mib`,
    /// `user`, and `stop` to remove it after the command.
    #[allow(
        clippy::too_many_arguments,
        reason = "run_action mirrors the declared-action fields, including optional stream redirection"
    )]
    fn run_action<'v>(
        argv: Value<'v>,
        inputs: Option<Value<'v>>,
        outputs: Option<Value<'v>>,
        clean_paths: Option<Value<'v>>,
        create_dirs: Option<Value<'v>>,
        cwd: Option<Value<'v>>,
        env: Option<Value<'v>>,
        toolchain_identity: Option<String>,
        identifier: Option<String>,
        cacheable: Option<bool>,
        inherit_parent_env: Option<bool>,
        depends_on_prior_actions: Option<bool>,
        stdout: Option<String>,
        stderr: Option<String>,
        sandbox: Option<String>,
        network: Option<String>,
        success_exit_codes: Option<Value<'v>>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] history: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
        #[starlark(require = named)] intermediate: Option<bool>,
        #[starlark(require = named)] private_artifact_outputs: Option<bool>,
        #[starlark(require = named)] read_only_outputs: Option<bool>,
        #[starlark(require = named)] resources: Option<Value<'v>>,
        #[starlark(require = named)] input_discovery: Option<Value<'v>>,
        #[starlark(require = named)] timeout_ms: Option<i64>,
        #[starlark(require = named)] ready_outputs: Option<Value<'v>>,
        #[starlark(require = named)] local_state: Option<Value<'v>>,
        #[starlark(require = named)] local_args: Option<Value<'v>>,
        #[starlark(require = named)] track_reads: Option<bool>,
        #[starlark(require = named)] untracked_entries: Option<Value<'v>>,
        #[starlark(require = named)] rewritten_inputs: Option<Value<'v>>,
        #[starlark(require = named)] requires_toolchain: Option<Value<'v>>,
        #[starlark(require = named)] relocatable: Option<bool>,
        #[starlark(require = named)] normalize_roots: Option<Value<'v>>,
        #[starlark(require = named)] secrets: Option<Value<'v>>,
        #[starlark(require = named)] secret_caching: Option<String>,
        #[starlark(require = named)] machine: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        validate_sandbox(sandbox.as_deref())?;
        validate_network(network.as_deref())?;
        let timeout_ms = timeout_ms
            .map(|value| {
                u64::try_from(value)
                    .ok()
                    .filter(|value| *value > 0)
                    .ok_or_else(|| anyhow!("run_action timeout_ms must be a positive integer"))
            })
            .transpose()?;
        let resources = unpack_resources(resources)?;
        let argv_value = argv;
        let argv = unpack_action_argv(argv, "argv")?;
        let inputs = inputs
            .map(|value| super::super::DeclaredInputs::unpack(value, "inputs"))
            .transpose()?
            .unwrap_or_default();
        let outputs = outputs
            .map(|value| unpack_string_list(value, "outputs"))
            .transpose()?
            .unwrap_or_default();
        let clean_paths = clean_paths
            .map(|value| unpack_string_list(value, "clean_paths"))
            .transpose()?
            .unwrap_or_default();
        let create_dirs = create_dirs
            .map(|value| unpack_string_list(value, "create_dirs"))
            .transpose()?
            .unwrap_or_default();
        let cwd = match cwd {
            None => None,
            Some(value) if value.is_none() => None,
            Some(value) => Some(
                value
                    .unpack_str()
                    .ok_or_else(|| anyhow::anyhow!("cwd must be a string or None"))?
                    .to_string(),
            ),
        };
        let mut env = env
            .map(super::toolchain_path::unpack_action_env)
            .transpose()?
            .unwrap_or_default();
        let programs = env
            .get("PATH")
            .is_some_and(|path| path.starts_with(struo_foundation::EXECUTION_ROOT_MARKER));
        let sandbox = if let Some(policy) = env.get_mut(struo_foundation::TOOL_SANDBOX_POLICY) {
            let mut runtimes: BTreeMap<String, String> = serde_json::from_str(policy)?;
            let entry = argv.args.iter().next().context("missing tool command")?;
            let paths = crate::analysis::store::with_store(|store| {
                struo_foundation::tool_runtime_files(
                    entry,
                    store.and_then(|store| store.execution.as_ref()),
                )
            })?;
            if programs && !paths.is_empty() {
                for path in struo_foundation::local::tools::program_libraries() {
                    runtimes.entry(path).or_default();
                }
            }
            for path in paths {
                runtimes.entry(path).or_default();
            }
            for (path, digest) in &mut runtimes {
                if digest.is_empty() && path.ends_with('/') {
                    *digest =
                        super::host::observed_runtime_tree_sha256(path.trim_end_matches('/'))?;
                } else if digest.is_empty() {
                    *digest = match struo_foundation::execution_tool::ExecutionTool::find(path)
                        .map_err(anyhow::Error::msg)?
                        .as_slice()
                    {
                        [(marker, tool)] if marker == path => tool.sha256.clone(),
                        _ => super::host::observed_file_sha256(path)?,
                    };
                }
            }
            *policy = serde_json::to_string(&runtimes)?;
            anyhow::ensure!(
                sandbox.as_deref() != Some("read-only-workspace"),
                "artifact tools require input staging"
            );
            Some("copied-inputs".to_owned())
        } else {
            sandbox
        };
        let toolchain = super::toolchain_path::declared_use(
            requires_toolchain,
            relocatable.unwrap_or(false),
            normalize_roots
                .map(|value| unpack_string_list(value, "normalize_roots"))
                .transpose()?
                .unwrap_or_default(),
            argv_value,
            || {
                argv.args
                    .iter()
                    .chain(argv.arg_files.iter().flat_map(|file| file.args.iter()))
                    .cloned()
                    .collect()
            },
            &env,
            &outputs,
        )?;
        let explicit_cache = cacheable == Some(true);
        let cacheable = cacheable.unwrap_or(true);
        let inherit_parent_env = inherit_parent_env.unwrap_or(false);
        let secrets = crate::analysis::ActionSecrets {
            by_variable: super::secrets::unpack_action_secrets(secrets)?,
            caching: super::secrets::unpack_secret_caching(secret_caching.as_deref())?,
        };
        anyhow::ensure!(
            // Set contents stay unexpanded here; the executor refuses a
            // marker anywhere in the final argv.
            !argv
                .args
                .literals()
                .chain(argv.arg_files.iter().flat_map(|file| file.args.literals()))
                .chain(env.values().map(String::as_str))
                .any(struo_foundation::contains_secret_marker),
            "run_action argv and env can't name a secret directly; pass it through secrets = {{\"VAR\": secret(...)}}"
        );
        if secrets.is_empty() {
            anyhow::ensure!(
                secret_caching.is_none(),
                "run_action secret_caching needs secrets; remove it or pass secrets = {{\"VAR\": secret(...)}}"
            );
        } else {
            anyhow::ensure!(
                !inherit_parent_env && !private_artifact_outputs.unwrap_or(false),
                "run_action secrets can't be combined with inherit_parent_env or private_artifact_outputs: the step would see credentials Struo can't hide, or write output it can't redact"
            );
            anyhow::ensure!(
                stdout.is_none() && stderr.is_none(),
                "run_action secrets can't be combined with stdout or stderr: Struo hides secret values in the output it shows and keeps, not in streams sent to a file"
            );
            match secrets.caching {
                crate::analysis::SecretCaching::Never => anyhow::ensure!(
                    !cacheable,
                    "run_action secrets require cacheable = False unless secret_caching is \"local\" or \"identity\": an action that uses a secret always runs by default, and Struo never reuses its result"
                ),
                crate::analysis::SecretCaching::Local | crate::analysis::SecretCaching::Identity => {
                    anyhow::ensure!(
                        cacheable,
                        "run_action secret_caching = {:?} reuses results; remove cacheable = False",
                        secret_caching.as_deref().unwrap_or_default()
                    );
                }
            }
            for (variable, spec) in &secrets.by_variable {
                anyhow::ensure!(
                    !env.contains_key(variable),
                    "run_action sets `{variable}` in both env and secrets; keep it in secrets"
                );
                env.insert(
                    variable.clone(),
                    struo_foundation::secret_marker(&spec.name),
                );
            }
        }
        anyhow::ensure!(
            sandbox.as_deref() == Some("read-only-workspace")
                || !env
                    .keys()
                    .chain(env.values())
                    .map(String::as_str)
                    .chain(cwd.as_deref())
                    .any(|value| value.contains("{{struo.private_root}}")),
            "private paths require read-only-workspace"
        );
        anyhow::ensure!(
            network.as_deref() != Some("bind-only")
                || sandbox.as_deref() == Some("read-only-workspace"),
            "bind-only requires read-only-workspace"
        );
        if sandbox.as_deref() == Some("read-only-workspace") {
            let capture = explicit_cache
                && network.as_deref() == Some("deny")
                && local_state.is_none_or(Value::is_none)
                && !inputs.is_empty()
                && toolchain_identity
                    .as_deref()
                    .is_some_and(|id| !id.is_empty())
                && stdout.is_some()
                && outputs.as_slice() == stdout.as_slice()
                && !track_reads.unwrap_or(false);
            anyhow::ensure!(
                (!cacheable || capture) && !inherit_parent_env && !intermediate.unwrap_or(false)
                    && matches!(network.as_deref(), Some("deny" | "bind-only"))
                    && clean_paths.is_empty() && create_dirs.is_empty()
                    && argv.arg_files.is_empty()
                    && !(stdout.is_some() && stdout == stderr)
                    && stdout.iter().chain(stderr.iter()).all(|path| outputs.contains(path))
                    && stdout.iter().chain(stderr.iter()).all(|pipe| {
                        outputs.iter().all(|output| output == pipe
                            || !(std::path::Path::new(output).starts_with(pipe)
                                || std::path::Path::new(pipe).starts_with(output)))
                    })
                    && outputs.iter().all(|path| path.starts_with(".struo/out/")),
                "read-only-workspace requires cacheable = False unless explicitly caching deterministic stdout with inputs, toolchain identity and denied network; use explicit environment, denied or bind-only network, outputs under .struo/out/, and no filesystem setup or intermediate outputs"
            );
        }
        // A cached result restores only its outputs, so a stream saved to a
        // file is one of them.
        let mut outputs = outputs;
        if cacheable {
            for path in stdout.iter().chain(&stderr) {
                if !outputs
                    .iter()
                    .any(|output| std::path::Path::new(path).starts_with(output))
                {
                    outputs.push(path.clone());
                }
            }
        }
        let track_reads = track_reads.unwrap_or(false);
        anyhow::ensure!(
            !track_reads || sandbox.as_deref() == Some("read-only-workspace"),
            "track_reads requires sandbox = \"read-only-workspace\""
        );
        let untracked_entries = untracked_entries
            .map(|value| unpack_string_list(value, "untracked_entries"))
            .transpose()?
            .unwrap_or_default();
        anyhow::ensure!(
            untracked_entries.is_empty() || track_reads,
            "untracked_entries requires track_reads = True"
        );
        anyhow::ensure!(
            untracked_entries
                .iter()
                .all(|name| !name.is_empty() && name != "." && name != ".." && !name.contains('/')),
            "untracked_entries must be plain directory entry names"
        );
        let rewritten_inputs = rewritten_inputs
            .map(|value| unpack_string_list(value, "rewritten_inputs"))
            .transpose()?
            .unwrap_or_default();
        if !rewritten_inputs.is_empty() {
            anyhow::ensure!(
                !cacheable || sandbox.as_deref() != Some("read-only-workspace"),
                "cacheable read-only-workspace commands cannot exempt rewritten_inputs from change checks"
            );
            anyhow::ensure!(
                local_state.is_none(),
                "rewritten_inputs cannot be used with local_state, whose command must leave its inputs unchanged"
            );
            let known = inputs.iter().collect::<std::collections::HashSet<_>>();
            if let Some(path) = rewritten_inputs.iter().find(|path| !known.contains(path)) {
                return Err(anyhow!("rewritten_inputs entry `{path}` is not in inputs"));
            }
        }
        if inherit_parent_env && sandbox.as_deref().is_some_and(|mode| mode != "off") {
            return Err(anyhow!(
                "run_action inherit_parent_env requires sandbox = \"off\""
            ));
        }
        let mut success_exit_codes = success_exit_codes
            .map(|value| unpack_i32_list(value, "success_exit_codes"))
            .transpose()?
            .unwrap_or_else(|| vec![0]);
        if success_exit_codes.is_empty() {
            anyhow::bail!("success_exit_codes must contain at least one exit code");
        }
        success_exit_codes.sort_unstable();
        success_exit_codes.dedup();
        let private_artifact_outputs = private_artifact_outputs.unwrap_or(false);
        if private_artifact_outputs {
            anyhow::ensure!(
                !cacheable && !inherit_parent_env && !intermediate.unwrap_or(false)
                    && sandbox.as_deref().is_none_or(|mode| mode == "off")
                    && argv.arg_files.is_empty(),
                "private_artifact_outputs requires an uncached command with sandbox off and no intermediate outputs, inherited environment, or argument files"
            );
            anyhow::ensure!(
                success_exit_codes == [0],
                "private_artifact_outputs requires success_exit_codes = [0]"
            );
        }
        let input_discovery = input_discovery
            .filter(|value| !value.is_none())
            .map(|value| unpack_input_discovery(value, &inputs, &outputs))
            .transpose()?;
        let ready_outputs: Vec<DeclaredReadyOutput> = ready_outputs
            .filter(|value| !value.is_none())
            .map(|value| -> anyhow::Result<_> {
                Ok(serde_json::from_value(value.to_json_value()?)?)
            })
            .transpose()?
            .unwrap_or_default();
        let mut ready_paths = std::collections::BTreeSet::new();
        for ready in &ready_outputs {
            struo_foundation::WorkspacePath::try_from(ready.path.as_str())?;
            anyhow::ensure!(
                outputs.contains(&ready.path),
                "ready_outputs path must be a declared output"
            );
            anyhow::ensure!(
                ready_paths.insert(&ready.path),
                "duplicate ready_outputs path"
            );
            anyhow::ensure!(
                matches!(ready.stream.as_str(), "stdout" | "stderr"),
                "ready_outputs stream must be stdout or stderr"
            );
            anyhow::ensure!(
                !ready.event.is_empty(),
                "ready_outputs event must not be empty"
            );
            anyhow::ensure!(
                if ready.stream == "stdout" {
                    stdout.is_none()
                } else {
                    stderr.is_none()
                },
                "ready_outputs cannot observe a redirected stream"
            );
        }
        let machine = machine
            .filter(|value| !value.is_none())
            .map(unpack_machine)
            .transpose()?;
        if machine.is_some() {
            anyhow::ensure!(
                !cacheable,
                "run_action machine requires cacheable = False: a command on a shared machine depends on what earlier commands left there"
            );
            anyhow::ensure!(
                secrets.is_empty()
                    && toolchain.is_none()
                    && input_discovery.is_none()
                    && ready_outputs.is_empty()
                    && local_state.is_none_or(Value::is_none)
                    && argv.arg_files.is_empty()
                    && clean_paths.is_empty()
                    && create_dirs.is_empty()
                    && stdout.is_none()
                    && stderr.is_none()
                    && sandbox.as_deref().is_none_or(|mode| mode == "off")
                    && network.is_none()
                    && !inherit_parent_env
                    && !private_artifact_outputs
                    && !track_reads,
                "run_action machine supports argv, inputs, outputs, env, cwd, resources, timeout_ms and success_exit_codes; remove the other execution options"
            );
        }
        let action = DeclaredAction {
            machine,
            secrets,
            local_state: crate::analysis::local_state::unpack(local_state, local_args)?,
            input_discovery,
            ready_outputs,
            presentation: unpack_presentation(presentation),
            history: unpack_history(history),
            resources,
            operation: None,
            argv: argv.args,
            arg_files: argv.arg_files,
            inputs,
            outputs,
            stdout,
            stderr,
            clean_paths,
            create_dirs,
            cwd,
            env,
            sandbox,
            network,
            timeout_ms,
            success_exit_codes,
            cacheable,
            inherit_parent_env,
            depends_on_prior_actions: depends_on_prior_actions.unwrap_or(true),
            intermediate: intermediate.unwrap_or(false),
            private_artifact_outputs,
            read_only_outputs: read_only_outputs.unwrap_or(false),
            track_reads,
            untracked_entries,
            rewritten_inputs,
            toolchain_identity,
            toolchain,
            identifier,
            display_name,
            source_files: unpack_source_files(source_files)?,
        };
        crate::analysis::local_state::validate(&action)?;
        record_action(action);
        Ok(NoneType)
    }
}

fn unpack_machine(value: Value<'_>) -> anyhow::Result<struo_foundation::MachineUse> {
    let machine: struo_foundation::MachineUse = serde_json::from_value(value.to_json_value()?)
        .context("run_action machine must be a dict with `name` and optional `image`, `disk_mib`, `user` and `stop`")?;
    anyhow::ensure!(
        !machine.name.is_empty(),
        "run_action machine needs a non-empty `name`"
    );
    anyhow::ensure!(
        machine.image.as_deref() != Some(""),
        "run_action machine `image` must not be empty; leave it out to use a machine that is already running"
    );
    anyhow::ensure!(
        machine.disk_mib.is_none() || machine.image.is_some(),
        "run_action machine `disk_mib` applies only to the command that starts the machine with `image`"
    );
    anyhow::ensure!(
        machine.disk_mib != Some(0),
        "run_action machine `disk_mib` must be positive"
    );
    Ok(machine)
}

fn unpack_input_discovery(
    value: Value<'_>,
    inputs: &crate::analysis::DeclaredInputs,
    outputs: &[String],
) -> anyhow::Result<DeclaredInputDiscovery> {
    let mut fields = unpack_string_or_list_dict(value)?;
    let mut string = |key: &str| match fields.remove(key) {
        Some(Field::String(value)) => Ok(value),
        _ => Err(anyhow!("input_discovery needs a string `{key}`")),
    };
    let depfile = string("depfile")?;
    let record = string("record")?;
    if outputs.contains(&record) || record == depfile {
        anyhow::bail!(
            "input_discovery record `{record}` must be a path of its own, not one of the action's outputs; Struo writes it after the command runs"
        );
    }
    let candidates = match fields.remove("candidates") {
        Some(Field::List(values)) => values,
        None => Vec::new(),
        Some(Field::String(_)) => anyhow::bail!("input_discovery `candidates` must be a list"),
    };
    if let Some(key) = fields.keys().next() {
        anyhow::bail!(
            "input_discovery has unknown key `{key}`; use depfile, record, and candidates"
        );
    }
    let declared = inputs.iter().collect::<std::collections::HashSet<_>>();
    if let Some(missing) = candidates.iter().find(|path| !declared.contains(path)) {
        anyhow::bail!("input_discovery candidate `{missing}` must be one of the action's inputs");
    }
    Ok(DeclaredInputDiscovery {
        depfile,
        record,
        candidates,
    })
}

enum Field {
    String(String),
    List(Vec<String>),
}

fn unpack_string_or_list_dict(value: Value<'_>) -> anyhow::Result<BTreeMap<String, Field>> {
    let dict = starlark::values::dict::DictRef::from_value(value)
        .ok_or_else(|| anyhow!("input_discovery must be a dict, got `{}`", value.get_type()))?;
    dict.iter()
        .map(|(key, value)| {
            let key = key
                .unpack_str()
                .ok_or_else(|| anyhow!("input_discovery keys must be strings"))?
                .to_string();
            let field = match value.unpack_str() {
                Some(text) => Field::String(text.to_string()),
                None => Field::List(unpack_string_list(value, &key)?),
            };
            Ok((key, field))
        })
        .collect()
}
