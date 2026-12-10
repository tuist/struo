//! Placeholders for paths inside a toolchain root.
//!
//! Analysis spells a path inside a toolchain installation as
//! `{{struo.toolchain:<instance>:<root>}}/<path>`, because where the
//! installation lives differs between machines. Only the guard that checks
//! the installation on the executing host may resolve the root.

pub use struo_toolchain_guard::{
    placeholder as toolchain_root_marker, PLACEHOLDER_PREFIX as TOOLCHAIN_PLACEHOLDER_PREFIX,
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

/// Whether `name` may appear in a placeholder as an instance or root name.
#[must_use]
pub fn is_toolchain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Every `(instance, root)` pair whose marker appears in `value`, in order.
///
/// # Errors
///
/// Returns a message when a marker is unterminated or names an invalid
/// instance or root.
pub fn toolchain_roots(value: &str) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find(TOOLCHAIN_PLACEHOLDER_PREFIX) {
        rest = &rest[start + TOOLCHAIN_PLACEHOLDER_PREFIX.len()..];
        let end = rest
            .find("}}")
            .ok_or("unterminated toolchain path placeholder")?;
        let (instance, root) = rest[..end]
            .split_once(':')
            .filter(|(instance, root)| is_toolchain_name(instance) && is_toolchain_name(root))
            .ok_or_else(|| format!("invalid toolchain path placeholder `{}`", &rest[..end]))?;
        found.push((instance.to_string(), root.to_string()));
        rest = &rest[end + 2..];
    }
    Ok(found)
}

/// Whether any value carries a toolchain placeholder.
pub fn contains_toolchain_placeholder<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    values
        .into_iter()
        .any(|value| value.contains(TOOLCHAIN_PLACEHOLDER_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_root_marker_in_a_value() {
        let value = format!(
            "--map-file={}/include/module.map:{}",
            toolchain_root_marker("compiler-12", "install"),
            toolchain_root_marker("runtime-3", "toolchain"),
        );
        assert_eq!(
            toolchain_roots(&value).unwrap(),
            [
                ("compiler-12".to_string(), "install".to_string()),
                ("runtime-3".to_string(), "toolchain".to_string()),
            ]
        );
        assert!(toolchain_roots("{{struo.toolchain:compiler").is_err());
        assert!(toolchain_roots("{{struo.toolchain:compiler}}").is_err());
        assert!(toolchain_roots("{{struo.toolchain:a/b:root}}").is_err());
        assert!(toolchain_roots("plain").unwrap().is_empty());
    }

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
        assert!(crate::Executor::resolve(&action(vec!["true".into()], vec![])).is_ok());
        for unguarded in [
            action(vec![format!("{marker}/bin/cc")], vec![]),
            action(
                vec!["tool".into()],
                vec![("SYSROOT".into(), marker.clone())],
            ),
        ] {
            assert!(matches!(
                crate::Executor::resolve(&unguarded),
                Err(crate::Error::ToolchainGuardUnavailable { .. })
            ));
        }
    }
}
