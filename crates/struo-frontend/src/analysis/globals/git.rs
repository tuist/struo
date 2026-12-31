use std::collections::BTreeMap;

use anyhow::{anyhow, ensure};
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::none::NoneType;
use starlark::values::Value;

use crate::analysis::presentation::{record_action, unpack_presentation, unpack_source_files};
use crate::analysis::store::{analysis_active, DeclaredAction, DeclaredActionOperation};

#[starlark_module]
pub(super) fn git_globals(builder: &mut GlobalsBuilder) {
    #[allow(clippy::too_many_arguments)]
    fn git_acquire<'v>(
        #[starlark(require = named)] url: &str,
        #[starlark(require = named)] revision: &str,
        #[starlark(require = named)] destination: &str,
        #[starlark(require = named)] submodules: &str,
        #[starlark(require = named, default = false)] omit_absolute_links: bool,
        #[starlark(require = named, default = false)] cache_only: bool,
        #[starlark(require = named)] identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        ensure!(
            matches!(revision.len(), 40 | 64) && revision.bytes().all(|b| b.is_ascii_hexdigit()),
            "git_acquire revision must be a full hexadecimal commit ID"
        );
        ensure!(
            matches!(submodules, "reject" | "recursive" | "omit"),
            "git_acquire submodules must be 'reject', 'recursive', or 'omit'"
        );
        let remainder = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("file://"))
            .ok_or_else(|| {
                anyhow!("git_acquire only supports anonymous HTTPS and absolute file:// URLs")
            })?;
        let authority = remainder.split('/').next().unwrap_or_default();
        ensure!(
            !authority.contains('@')
                && !url.contains(['?', '#'])
                && !url.contains('\\')
                && !url.chars().any(char::is_control),
            "git_acquire URLs cannot contain credentials, query strings, fragments or controls"
        );
        if url.starts_with("file://") {
            ensure!(
                remainder.starts_with('/') || remainder.starts_with("localhost/"),
                "git_acquire file:// URLs must name an absolute local path"
            );
        } else {
            ensure!(!authority.is_empty(), "git_acquire HTTPS URL needs a host");
        }
        let path = struo_foundation::WorkspacePath::try_from(destination)?;
        ensure!(
            !path.as_str().is_empty(),
            "git_acquire destination must not be the workspace root"
        );
        record_action(DeclaredAction {
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_foundation::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::GitAcquire {
                url: url.to_string(),
                revision: revision.to_ascii_lowercase(),
                destination: destination.to_string(),
                submodules: submodules.to_string(),
                omit_absolute_links,
                cache_only,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![destination.to_string()],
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
            depends_on_prior_actions: false,
            intermediate: false,
            private_artifact_outputs: false,
            read_only_outputs: false,
            track_reads: false,
            machine: None,
            untracked_entries: Vec::new(),
            rewritten_inputs: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(identifier.unwrap_or_else(|| format!("git_acquire:{destination}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Acquire {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        });
        Ok(NoneType)
    }
}

#[cfg(test)]
mod tests {
    use crate::analysis::globals::globals_for_prelude;
    use crate::analysis::store::{with_active_store, AnalysisStore, DeclaredActionOperation};
    use starlark::environment::Module;
    use starlark::eval::Evaluator;
    use starlark::syntax::{AstModule, Dialect};

    fn evaluate(source: &str) -> starlark::Result<()> {
        Module::with_temp_heap(|module| {
            let ast = AstModule::parse("git.star", source.to_string(), &Dialect::Standard)?;
            Evaluator::new(&module).eval_module(ast, &globals_for_prelude())?;
            Ok(())
        })
    }

    #[test]
    fn git_acquire_declares_a_cacheable_directory_without_host_work() {
        let workspace = tempfile::tempdir().unwrap();
        let store = AnalysisStore::new(workspace.path().to_path_buf(), "p".into(), "out".into());
        let (store, result) = with_active_store(store, || {
            evaluate(
                r#"git_acquire(
            url = "file:///does-not-exist/source", revision = "AB" * 20,
            destination = "out/source", submodules = "reject")"#,
            )
        });
        result.unwrap();
        assert_eq!(store.actions.len(), 1);
        let action = &store.actions[0];
        assert!(action.cacheable);
        assert!(action.inputs.is_empty());
        assert_eq!(action.outputs, ["out/source"]);
        assert!(store.observations.entries().is_empty());
        assert!(
            matches!(&action.operation, Some(DeclaredActionOperation::GitAcquire { revision, submodules, .. }) if revision == &"ab".repeat(20) && submodules == "reject")
        );
    }

    #[test]
    fn git_acquire_rejects_unpinned_credentialed_and_unknown_policy_requests() {
        for arguments in [
            "url = 'https://example.test/source', revision = 'HEAD', destination = 'out', submodules = 'reject'",
            "url = 'https://user:secret@example.test/source', revision = 'ab' * 20, destination = 'out', submodules = 'reject'",
            "url = 'ssh://example.test/source', revision = 'ab' * 20, destination = 'out', submodules = 'reject'",
            "url = 'https://example.test/source', revision = 'ab' * 20, destination = 'out', submodules = 'branch'",
            "url = 'https://example.test/source', revision = 'ab' * 20, destination = 'out'",
            "url = 'https://example.test/source', revision = 'ab' * 20, destination = '../out', submodules = 'reject'",
        ] {
            let workspace = tempfile::tempdir().unwrap();
            let store = AnalysisStore::new(workspace.path().to_path_buf(), "p".into(), "out".into());
            let (store, result) = with_active_store(store, || evaluate(&format!("git_acquire({arguments})")));
            assert!(result.is_err(), "{arguments}");
            assert!(store.actions.is_empty());
        }
    }
}
