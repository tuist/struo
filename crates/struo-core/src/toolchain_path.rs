//! Placeholders for paths inside a toolchain root.
//!
//! Analysis spells a path inside a toolchain installation as
//! `{{struo.toolchain:<instance>:<root>}}/<path>`, because where the
//! installation lives differs between machines. Only the guard that checks
//! the installation on the executing host may resolve the root.

pub use struo_foundation::toolchain_path::{
    contains_toolchain_placeholder, is_toolchain_name, toolchain_root_marker, toolchain_roots,
    TOOLCHAIN_PLACEHOLDER_PREFIX,
};

/// Pin `root` to the installation on this host whose evidence matches, so
/// that the key of an action whose outputs depend on where the toolchain is
/// installed names that location. When nothing matches, the root keeps no
/// candidates and the guard reports `toolchain_unavailable` before the
/// command runs.
///
/// Blocks while it hashes an installation, at most once per installation
/// per process; the local guard supervisor reuses the result.
pub fn pin_to_host(root: &mut crate::toolchain_guard::Root) {
    let found = crate::execute::toolchain_guard::verified_installation(root);
    root.env = None;
    root.candidates = found
        .as_deref()
        .and_then(crate::toolchain_guard::literal_candidate)
        .into_iter()
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executors_refuse_placeholders_until_a_guard_resolves_them() {
        let action = |argv: Vec<String>, env: Vec<(String, String)>| crate::Action::RunCommand {
            argv,
            env: env.into_iter().collect(),
            cwd: None,
            input_digest: None,
            inputs: vec![],
            outputs: vec![],
            stdout_path: None,
            stderr_path: None,
            output_symlink_mode: crate::OutputSymlinkMode::default(),
            resources: crate::ResourceRequest::default(),
            sandbox: crate::SandboxMode::default(),
            network: crate::NetworkPolicy::default(),
            timeout_ms: None,
            success_exit_codes: vec![0],
            remote: None,
            toolchain_guard: None,
        };
        let marker = toolchain_root_marker("fixture", "install");
        assert!(crate::resolve_executor(&action(vec!["true".into()], vec![])).is_ok());
        for unguarded in [
            action(vec![format!("{marker}/bin/cc")], vec![]),
            action(
                vec!["tool".into()],
                vec![("SYSROOT".into(), marker.clone())],
            ),
        ] {
            assert!(matches!(
                crate::resolve_executor(&unguarded),
                Err(crate::Error::ToolchainGuardUnavailable { .. })
            ));
        }
    }
}
