use crate::{Action, Error, Result};
pub use struo_foundation::{Executor, ResourceDomain};

#[allow(clippy::too_many_lines)]
pub fn resolve_executor(action: &Action) -> Result<Executor> {
    if let Action::RunCommand {
        argv,
        env,
        remote,
        toolchain_guard,
        ..
    } = action
    {
        if env.contains_key(crate::local::tools::LEGACY_POLICY) {
            return Err(Error::InvalidContractValidation {
                reason: "obsolete tool sandbox policy; regenerate the action with the current Struo version".into(),
            });
        }
        if argv.iter().any(|arg| crate::contains_secret_marker(arg))
            || env.values().any(|value| {
                crate::contains_secret_marker(value) && crate::secret_marker_name(value).is_none()
            })
        {
            return Err(Error::SecretsUnavailable {
                reason: "a secret can only be a whole environment value, never part of an argument or of a longer value".into(),
            });
        }
        let runs_elsewhere = remote.as_deref().is_some_and(|binding| {
            Executor::from_binding(binding).map_or(true, |executor| executor != Executor::Local)
        });
        if runs_elsewhere
            && env
                .values()
                .any(|value| crate::contains_secret_marker(value))
        {
            return Err(Error::SecretsUnavailable {
                reason: "actions that use secrets run only on this machine, so their values never leave it; run this target without a remote execution provider".into(),
            });
        }
        if toolchain_guard.is_none()
            && crate::toolchain_path::contains_toolchain_placeholder(
                argv.iter().chain(env.values()).map(String::as_str),
            )
        {
            return Err(Error::ToolchainGuardUnavailable {
                reason: "this action names paths inside a toolchain root without declaring requires_toolchain, so no guard can resolve them".into(),
            });
        }
        if toolchain_guard.is_some()
            && remote.as_deref().is_some_and(|binding| {
                !Executor::from_binding(binding).is_ok_and(Executor::supervises_commands)
            })
        {
            return Err(Error::ToolchainGuardUnavailable {
                reason: "only executors whose commands Struo supervises run actions that require a toolchain; run this action locally or on such an executor".into(),
            });
        }
    }
    let Action::RunCommand {
        remote: Some(binding),
        network,
        stdout_path,
        stderr_path,
        output_symlink_mode,
        ..
    } = action
    else {
        return Ok(Executor::Local);
    };
    let executor = Executor::from_binding(binding)?;
    if executor == Executor::Blaxel
        && binding
            .properties
            .get("workspace")
            .and_then(serde_json::Value::as_str)
            .is_none_or(|workspace| workspace.trim().is_empty())
    {
        return Err(Error::RemoteProviderConfig {
            provider: binding.provider.clone(),
            message: "Blaxel requires properties.workspace before cache lookup; set STRUO_BLAXEL_WORKSPACE or BL_WORKSPACE for the CLI, or bind the workspace explicitly".into(),
        });
    }
    if executor == Executor::Vercel
        && [&binding.account, &binding.project]
            .iter()
            .any(|value| value.as_deref().is_none_or(|value| value.trim().is_empty()))
    {
        return Err(Error::RemoteProviderConfig {
            provider: binding.provider.clone(),
            message: "Vercel requires nonempty account and project in the execution binding before cache lookup; the CLI can bind VERCEL_TEAM_ID and VERCEL_PROJECT_ID".into(),
        });
    }
    if executor != Executor::Local {
        let unsupported = |requirement| Err(executor.unsupported(requirement).into());
        if network.is_denied() && executor != Executor::TuistSandbox {
            return unsupported("network denial");
        }
        if !matches!(
            executor,
            Executor::Tuist | Executor::TuistSandbox | Executor::Reapi
        ) && (stdout_path.is_some() || stderr_path.is_some())
        {
            return unsupported("stdout/stderr path redirection");
        }
        if !output_symlink_mode.is_default() {
            return unsupported("non-default output symlink policy");
        }
    }
    Ok(executor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RemoteExecution;

    #[test]
    fn only_supervising_executors_run_guarded_actions() {
        let guarded = |executor: Option<&str>| {
            let remote = executor.map(|executor| {
                let mut binding = RemoteExecution::provider("pool");
                binding.executor = Some(executor.into());
                binding.environment = Some("image".into());
                Box::new(binding)
            });
            Action::RunCommand {
                argv: vec!["{{struo.toolchain:compiler-12/home}}/bin/cc".into()],
                env: std::collections::BTreeMap::new(),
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
                remote,
                toolchain_guard: Some(Box::default()),
            }
        };
        assert_eq!(resolve_executor(&guarded(None)).unwrap(), Executor::Local);
        assert_eq!(
            resolve_executor(&guarded(Some("tuist-sandbox"))).unwrap(),
            Executor::TuistSandbox
        );
        assert!(matches!(
            resolve_executor(&guarded(Some("docker"))),
            Err(Error::ToolchainGuardUnavailable { .. })
        ));
    }
}
