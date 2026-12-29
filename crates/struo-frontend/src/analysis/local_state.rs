#![allow(clippy::unnecessary_wraps)]

use anyhow::{ensure, Context, Result};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::none::NoneOr;
use starlark::values::Value;

use super::store::{with_store, AnalysisStore, DeclaredAction, DeclaredLocalState, LocalStateUse};
use super::values::json_to_value;

const PREFIX: &str = ".struo/local-execution-state/data/";
const LINKS: &str = ".struo/local-execution-state/links/";

/// Whether a command may keep state. `optional` says it also builds without.
fn allowed(store: &AnalysisStore, optional: bool) -> bool {
    match store.local_execution_state {
        LocalStateUse::Never => false,
        LocalStateUse::Optional => optional,
        LocalStateUse::Always => true,
    }
}

#[starlark_module]
pub(super) fn globals(builder: &mut GlobalsBuilder) {
    fn local_execution_state_enabled(
        #[starlark(require = named, default = false)] optional: bool,
    ) -> anyhow::Result<bool> {
        with_store(|store| {
            if let Some(store) = store {
                ensure!(
                    !store.resolving_graph,
                    "local_execution_state_enabled is only available during target implementation, not graph resolution"
                );
                Ok(allowed(store, optional))
            } else {
                Ok(false)
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn local_execution_state<'v>(
        namespace: &str,
        key: Value<'v>,
        compatibility: Value<'v>,
        estimated_growth_bytes: i64,
        #[starlark(require = named)] compatibility_inputs: Option<Value<'v>>,
        #[starlark(require = named)] timestamp_inputs: Option<Value<'v>>,
        #[starlark(require = named)] outputs: Option<Value<'v>>,
        #[starlark(require = named)] portable: Option<bool>,
        #[starlark(require = named)] intact_exit_codes: Option<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] output_dir: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        with_store(|store| {
            ensure!(
                !store.is_some_and(|store| store.resolving_graph),
                "local_execution_state is only available during target implementation, not graph resolution"
            );
            Ok(())
        })?;
        ensure!(
            !namespace.is_empty()
                && namespace.len() <= 128
                && namespace
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_')),
            "local_execution_state namespace must be a bounded versioned identifier"
        );
        ensure!(
            estimated_growth_bytes > 0,
            "local_execution_state estimated_growth_bytes must be positive"
        );
        let build_dir = with_store(|store| store.map_or_default(|store| store.build_dir.clone()));
        let family = serde_json::to_vec(&(namespace, key.to_json_value()?, build_dir))?;
        let compatibility = serde_json::to_vec(&compatibility.to_json_value()?)?;
        ensure!(
            family.len() <= 65536 && compatibility.len() <= 65536,
            "local_execution_state identity exceeds 64 KiB"
        );
        let family = super::globals::sha256_hex(&family);
        let output_dir = output_dir.into_option();
        let descriptor = DeclaredLocalState {
            path: format!("{PREFIX}{family}"),
            compatibility: super::globals::sha256_hex(&compatibility),
            estimated_growth_bytes: u64::try_from(estimated_growth_bytes)?,
            compatibility_inputs: compatibility_inputs
                .map(|value| super::values::unpack_string_list(value, "compatibility_inputs"))
                .transpose()?
                .unwrap_or_default(),
            timestamp_inputs: timestamp_inputs
                .map(|value| super::values::unpack_string_list(value, "timestamp_inputs"))
                .transpose()?
                .unwrap_or_default(),
            outputs: outputs
                .map(|value| super::values::unpack_string_dict(value, "outputs"))
                .transpose()?
                .unwrap_or_default(),
            portable: portable.unwrap_or(false),
            intact_exit_codes: intact_exit_codes
                .map(|value| super::globals::unpack_i32_list(value, "intact_exit_codes"))
                .transpose()?
                .unwrap_or_default(),
            output_dir: output_dir.map(str::to_owned),
            output_link: output_dir.map(|_| format!("{LINKS}{family}")),
            args: Vec::new(),
        };
        Ok(json_to_value(
            eval.heap(),
            &serde_json::to_value(descriptor)?,
        ))
    }
}

pub(super) fn unpack(
    value: Option<Value<'_>>,
    args: Option<Value<'_>>,
) -> Result<Option<DeclaredLocalState>> {
    let args = args
        .map(|value| super::values::unpack_string_list(value, "local_args"))
        .transpose()?
        .unwrap_or_default();
    let state = unpack_state(value)?;
    ensure!(
        args.is_empty() || state.is_some(),
        "local_args needs local_state; pass both or neither"
    );
    Ok(state.map(|state| DeclaredLocalState { args, ..state }))
}

fn unpack_state(value: Option<Value<'_>>) -> Result<Option<DeclaredLocalState>> {
    value
        .filter(|value| !value.is_none())
        .map(|value| {
            let state: DeclaredLocalState = serde_json::from_value(value.to_json_value()?)
                .context("local_state must be a local_execution_state descriptor")?;
            ensure!(
                state.path.strip_prefix(PREFIX).is_some_and(is_digest)
                    && is_digest(&state.compatibility),
                "local_state must use a safe managed family path and compatibility digest"
            );
            ensure!(
                state.estimated_growth_bytes > 0,
                "local_state estimated_growth_bytes must be positive"
            );
            Ok(state)
        })
        .transpose()
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn overlaps(state: &str, path: &str) -> Result<bool> {
    ensure!(
        !path.contains('\\') && !path.contains(':') && !std::path::Path::new(path).is_absolute(),
        "local_state conflicts require workspace-relative paths"
    );
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                ensure!(parts.pop().is_some(), "local_state path escapes workspace");
            }
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    Ok(path.is_empty()
        || state == path
        || state.starts_with(&(path.clone() + "/"))
        || path.starts_with(&(state.to_owned() + "/")))
}

fn validate_paths(state: &str, action: &DeclaredAction) -> Result<()> {
    for path in action
        .inputs
        .iter()
        .chain(action.outputs.iter())
        .chain(action.clean_paths.iter())
        .chain(action.create_dirs.iter())
        .chain(action.stdout.iter())
        .chain(action.stderr.iter())
        .chain(action.arg_files.iter().map(|file| &file.path))
    {
        ensure!(
            !overlaps(state, path)?,
            "local_state overlaps declared input, output or setup path `{path}`"
        );
    }
    if let Some(discovery) = &action.input_discovery {
        for path in [&discovery.depfile, &discovery.record] {
            ensure!(
                !overlaps(state, path)?,
                "local_state overlaps input discovery path `{path}`"
            );
        }
    }
    if let Some(super::DeclaredActionOperation::PreparePath { path, .. }) = &action.operation {
        ensure!(
            !overlaps(state, path)?,
            "local_state overlaps prepared path `{path}`"
        );
    }
    Ok(())
}

fn validate_output_dir(action: &DeclaredAction, state: &DeclaredLocalState) -> Result<()> {
    ensure!(
        state.output_link.is_some() == state.output_dir.is_some(),
        "local_state output_link must come from local_execution_state(output_dir = ...)"
    );
    if let (Some(directory), Some(link)) = (&state.output_dir, &state.output_link) {
        struo_foundation::WorkspacePath::try_from(directory.as_str())?;
        ensure!(
            link.strip_prefix(LINKS) == state.path.strip_prefix(PREFIX),
            "local_state must use a safe managed output link"
        );
        ensure!(
            !state.args.is_empty() && state.outputs.is_empty(),
            "local_state output_dir needs local_args that write every output through output_link, and no outputs mapping"
        );
        for output in &action.outputs {
            ensure!(
                output
                    .strip_prefix(directory.as_str())
                    .is_some_and(|rest| rest.starts_with('/')),
                "local_state output_dir `{directory}` must hold every declared output, but `{output}` is outside it"
            );
        }
    }
    Ok(())
}

pub(super) fn validate(action: &DeclaredAction) -> Result<()> {
    if with_store(|store| store.is_some_and(|store| allowed(store, true))) {
        validate_paths(".struo/local-execution-state", action)?;
    }
    if let Some(state) = &action.local_state {
        ensure!(
            with_store(|store| store.is_some_and(|store| allowed(store, !state.args.is_empty()))),
            "local_state requires local_execution_state_enabled() capability; pass optional = True only when local_args holds the arguments that use the state"
        );
        ensure!(
            !state.portable || state.timestamp_inputs.is_empty(),
            "portable local_state cannot use timestamp_inputs"
        );
        for (name, paths) in [
            ("compatibility_inputs", &state.compatibility_inputs),
            ("timestamp_inputs", &state.timestamp_inputs),
        ] {
            ensure!(
                paths.len() <= 1024 && paths.iter().map(String::len).sum::<usize>() <= 65536,
                "local_state {name} exceeds its bound"
            );
            for path in paths {
                struo_foundation::WorkspacePath::try_from(path.as_str())?;
                ensure!(
                    action.inputs.iter().any(|input| input == path),
                    "local_state {name} must be declared action inputs: `{path}`"
                );
            }
        }
        ensure!(
            state.outputs.len() <= 1024
                && state
                    .outputs
                    .iter()
                    .map(|(out, source)| out.len() + source.len())
                    .sum::<usize>()
                    <= 65536,
            "local_state outputs exceeds its bound"
        );
        validate_output_dir(action, state)?;
        for (output, source) in &state.outputs {
            struo_foundation::WorkspacePath::try_from(output.as_str())?;
            struo_foundation::WorkspacePath::try_from(source.as_str())?;
            ensure!(
                !source.is_empty()
                    && source
                        .split('/')
                        .all(|part| !part.is_empty() && part != "." && part != ".."),
                "local_state output sources must be relative files inside their state family"
            );
            ensure!(
                action.outputs.contains(output),
                "local_state outputs must name declared action outputs: `{output}`"
            );
            ensure!(
                !action.ready_outputs.iter().any(|ready| &ready.path == output),
                "local_state outputs are published after the command exits and cannot be ready outputs: `{output}`"
            );
        }
        validate_paths(&state.path, action)?;
    }
    with_store(|store| {
        if let Some(store) = store {
            if !allowed(store, true) && action.local_state.is_none() {
                return Ok(());
            }
            for previous in &store.actions {
                if let Some(state) = &previous.local_state {
                    validate_paths(&state.path, action)?;
                    ensure!(
                        action
                            .local_state
                            .as_ref()
                            .is_none_or(|current| current.path != state.path),
                        "local_state family is already owned by another action"
                    );
                }
                if let Some(state) = &action.local_state {
                    validate_paths(&state.path, previous)?;
                }
            }
        }
        Ok(())
    })
}

pub(super) fn validate_actions(store: &AnalysisStore) -> Result<()> {
    let actions = &store.actions;
    if allowed(store, true) {
        for action in actions {
            validate_paths(".struo/local-execution-state", action)?;
        }
    }
    for owner in actions.iter().filter(|action| action.local_state.is_some()) {
        let state = owner.local_state.as_ref().expect("filtered local state");
        for action in actions {
            validate_paths(&state.path, action)?;
        }
    }
    Ok(())
}
