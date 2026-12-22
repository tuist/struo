//! Tool-environment selection.
//!
//! Cache keys are only honest if every environment variable an action
//! observes is part of the [`Action`](crate::Action). Plugins therefore
//! pick a small allowlist of variables to forward instead of inheriting
//! the parent environment wholesale. Doing the selection in one place
//! keeps the policy uniform across plugins: the same baseline keys,
//! with each plugin adding only the keys its toolchain genuinely needs.

use std::collections::BTreeMap;
use std::env;

use crate::execution_path::HOME_MARKER;

mod mise;
mod mise_runtime;
mod path;
mod worker;

pub(crate) use mise_runtime::asset_for;
pub use worker::WorkerPoolSpec;

pub use mise::{
    workspace_executable, workspace_has_mise_config, workspace_mise_command, workspace_mise_env,
    workspace_prepare_tools, workspace_prepared_tool_env, workspace_tool, workspace_tool_command,
    workspace_tool_env, workspace_tool_env_with_executables, workspace_tool_var, ToolEnvError,
};
pub use mise_runtime::{managed_mise, managed_mise_path, MANAGED_MISE_VERSION};
pub use path::is_mise_shim;

/// Variables every spawned tool action wants regardless of toolchain.
/// `PATH` and `HOME` are universal; adding more here would silently
/// expand every plugin's cache key, so the list is kept deliberately
/// small.
const BASE_KEYS: &[&str] = &["PATH", "HOME"];

/// Build a tool environment for a spawned action.
///
/// Returns a deterministic map containing `PATH`, `HOME`, and every
/// `extra_keys` entry that is set in the parent environment. Pass
/// plugin-specific keys (e.g. `RUSTUP_TOOLCHAIN`, `DEVELOPER_DIR`)
/// through `extra_keys`. Duplicates between `BASE_KEYS` and
/// `extra_keys` are harmless.
///
/// Unless `extra_keys` names it, `HOME` is spelled as a marker the
/// runner resolves to the executing user's home, matching actions that
/// run through mise, so users with different homes share results.
pub fn tool_env(extra_keys: &[&str]) -> BTreeMap<String, String> {
    select_tool_env(env::vars(), extra_keys)
}

/// Pure selector used by [`tool_env`]; exposed so callers (and tests)
/// can drive the policy with an arbitrary iterator instead of the live
/// process environment.
pub fn select_tool_env<I>(vars: I, extra_keys: &[&str]) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut allowed: Vec<&str> = BASE_KEYS.to_vec();
    allowed.extend(extra_keys.iter().copied());
    let portable_home = !cfg!(windows) && !extra_keys.contains(&"HOME");
    vars.into_iter()
        .filter(|(k, _)| allowed.contains(&k.as_str()))
        .map(|(k, v)| {
            if portable_home && k == "HOME" {
                (k, HOME_MARKER.to_string())
            } else {
                (k, v)
            }
        })
        .collect()
}

fn select_extra_env(
    vars: &BTreeMap<String, String>,
    extra_keys: &[&str],
) -> BTreeMap<String, String> {
    extra_keys
        .iter()
        .filter_map(|key| {
            vars.get(*key)
                .map(|value| ((*key).to_string(), value.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwards_base_keys() {
        let env = select_tool_env(
            [
                ("PATH".into(), "/usr/bin".into()),
                ("HOME".into(), "/h".into()),
                ("UNRELATED".into(), "leak".into()),
            ],
            &[],
        );
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        let home = if cfg!(windows) { "/h" } else { HOME_MARKER };
        assert_eq!(env.get("HOME").map(String::as_str), Some(home));
        assert!(!env.contains_key("UNRELATED"));
    }

    #[test]
    fn declared_home_keeps_its_value() {
        let env = select_tool_env([("HOME".into(), "/h".into())], &["HOME"]);
        assert_eq!(env.get("HOME").map(String::as_str), Some("/h"));
    }

    #[test]
    fn extra_keys_are_admitted_when_present() {
        let env = select_tool_env(
            [
                ("PATH".into(), "/usr/bin".into()),
                ("RUSTUP_TOOLCHAIN".into(), "1.86.0".into()),
                ("CARGO_HOME".into(), "/c".into()),
                ("UNRELATED".into(), "leak".into()),
            ],
            &["RUSTUP_TOOLCHAIN", "CARGO_HOME"],
        );
        assert_eq!(
            env.get("RUSTUP_TOOLCHAIN").map(String::as_str),
            Some("1.86.0")
        );
        assert_eq!(env.get("CARGO_HOME").map(String::as_str), Some("/c"));
        assert!(!env.contains_key("UNRELATED"));
    }

    #[test]
    fn missing_extras_are_silently_dropped() {
        // An extra key is "include if set" - it is not an error for the
        // parent env to lack it.
        let env = select_tool_env(
            [("PATH".into(), "/usr/bin".into())],
            &["RUSTUP_TOOLCHAIN", "DEVELOPER_DIR"],
        );
        assert_eq!(env.len(), 1);
    }

    #[test]
    fn duplicate_extras_do_not_double_emit() {
        let env = select_tool_env(
            [
                ("PATH".into(), "/usr/bin".into()),
                ("HOME".into(), "/h".into()),
            ],
            &["PATH", "HOME"],
        );
        assert_eq!(env.len(), 2);
    }

    #[test]
    fn arbitrary_prefixed_keys_are_not_admitted() {
        // Earlier policy forwarded `MISE_*` verbatim; today actions
        // must declare every variable they depend on, no prefix
        // passthrough. This test pins the contract.
        let env = select_tool_env(
            [
                ("PATH".into(), "/usr/bin".into()),
                ("MISE_TRUSTED_CONFIG_PATHS".into(), "/ws".into()),
            ],
            &[],
        );
        assert_eq!(env.len(), 1);
        assert!(!env.contains_key("MISE_TRUSTED_CONFIG_PATHS"));
    }

    #[test]
    fn select_extra_env_does_not_forward_path() {
        let env = BTreeMap::from([
            ("PATH".to_string(), "/global".to_string()),
            ("RUSTUP_TOOLCHAIN".to_string(), "1.86.0".to_string()),
        ]);
        let selected = select_extra_env(&env, &["RUSTUP_TOOLCHAIN"]);
        assert_eq!(
            selected.get("RUSTUP_TOOLCHAIN").map(String::as_str),
            Some("1.86.0")
        );
        assert!(!selected.contains_key("PATH"));
    }
}
