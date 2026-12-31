use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::none::NoneType;
use starlark::values::Value;

use crate::analysis::presentation::{record_action, unpack_presentation, unpack_source_files};
use crate::analysis::store::{analysis_active, DeclaredAction, DeclaredActionOperation};
use crate::analysis::values::unpack_string_dict;

#[starlark_module]
pub(super) fn fetch_response_globals(builder: &mut GlobalsBuilder) {
    #[allow(clippy::too_many_arguments)]
    fn fetch_response<'v>(
        #[starlark(require = named)] url: &str,
        #[starlark(require = named)] destination: &str,
        #[starlark(require = named)] trust_identity: &str,
        #[starlark(require = named)] refresh_identity: &str,
        #[starlark(require = named)] max_bytes: i64,
        #[starlark(require = named)] git_revision: Option<String>,
        #[starlark(require = named, default = false)] git_object_prefix: bool,
        #[starlark(require = named)] request_headers: Option<Value<'v>>,
        #[starlark(require = named)] response_headers: Option<Value<'v>>,
        #[starlark(require = named, default = false)] allow_not_found: bool,
        #[starlark(require = named, default = false)] capture_errors: bool,
        #[starlark(require = named, default = false)] follow_redirects: bool,
        #[starlark(require = named, default = false)] cache_only: bool,
        #[starlark(require = named)] integrity: Option<Value<'v>>,
        #[starlark(require = named, default = false)] record_sha256: bool,
        #[starlark(require = named)] authorization_env: Option<String>,
        #[starlark(require = named)] memory_bytes: Option<i64>,
        #[starlark(require = named)] identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let request_headers = request_headers
            .map(|value| unpack_string_dict(value, "request_headers"))
            .transpose()?
            .unwrap_or_default();
        let mut response_headers = response_headers
            .map(|value| super::unpack_string_list(value, "response_headers"))
            .transpose()?
            .unwrap_or_default();
        response_headers.sort();
        response_headers.dedup();
        ensure!(max_bytes > 0, "fetch_response max_bytes must be positive");
        let memory_bytes = super::file_actions::network_memory(memory_bytes, "fetch_response")?;
        ensure!(
            !trust_identity.trim().is_empty() && !refresh_identity.trim().is_empty(),
            "fetch_response trust_identity and refresh_identity must not be blank"
        );
        ensure!(
            authorization_env
                .as_ref()
                .is_none_or(|name| !name.trim().is_empty()),
            "fetch_response authorization_env must not be blank"
        );
        let git_source = url.strip_prefix("git+");
        ensure!(
            git_revision.is_none() || git_source.is_some(),
            "git_revision requires a git+ source"
        );
        ensure!(
            !git_object_prefix || git_revision.is_some(),
            "git_object_prefix requires git_revision"
        );
        if let Some(revision) = &git_revision {
            ensure!(
                !revision.is_empty() && revision.len() <= 4096
                    && !revision.starts_with('-') && !revision.contains(':')
                    && !revision.chars().any(char::is_whitespace)
                    && !revision.chars().any(char::is_control),
                "git_revision must be a bounded commit expression without options, paths or whitespace"
            );
            if git_object_prefix {
                let prefix = revision.split(['~', '^']).next().unwrap_or_default();
                ensure!(
                    (4..=64).contains(&prefix.len())
                        && prefix.bytes().all(|byte| byte.is_ascii_hexdigit()),
                    "git_object_prefix requires an initial 4 to 64 hexadecimal digits"
                );
            }
        }
        let parsed =
            url::Url::parse(git_source.unwrap_or(url)).context("fetch_response invalid URL")?;
        if git_source.is_some() {
            ensure!(
                matches!(parsed.scheme(), "file" | "https")
                    && parsed.query().is_none()
                    && !url.contains('\\') && !url.chars().any(char::is_control),
                "Git reference observations require anonymous HTTPS or absolute file URLs without queries, controls or backslashes"
            );
            ensure!(!allow_not_found && integrity.is_none_or(Value::is_none) && !record_sha256 && authorization_env.is_none(),
                "Git reference observations do not support allow_not_found, integrity, record_sha256 or authorization_env");
            ensure!(
                !capture_errors && !follow_redirects,
                "HTTP response policy is not supported for Git observations"
            );
        }
        ensure!(
            matches!(parsed.scheme(), "http" | "https" | "file")
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.fragment().is_none(),
            "fetch_response needs an HTTP(S) or absolute file URL without user-info or fragments"
        );
        if parsed.scheme() == "file" {
            ensure!(
                parsed.query().is_none()
                    && parsed.host_str().is_none_or(|host| host == "localhost")
                    && git_source.is_none_or(|source| parsed.as_str() == source)
                    && parsed.to_file_path().is_ok_and(|path| path.is_absolute()),
                "fetch_response file URL must name an absolute local path without a query"
            );
        }
        let path = struo_foundation::WorkspacePath::try_from(destination)?;
        ensure!(
            !path.as_str().is_empty(),
            "fetch_response destination must not be the workspace root"
        );
        let integrity = integrity
            .filter(|value| !value.is_none())
            .map(super::file_actions::unpack_integrity)
            .transpose()?;
        record_action(DeclaredAction {
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: super::file_actions::network_resources(memory_bytes),
            local_state: None,
            operation: Some(DeclaredActionOperation::FetchResponse {
                url: url.to_owned(),
                git_revision,
                git_object_prefix,
                destination: destination.to_owned(),
                trust_identity: trust_identity.to_owned(),
                refresh_identity: refresh_identity.to_owned(),
                max_bytes: u64::try_from(max_bytes)?,
                request_headers,
                response_headers,
                allow_not_found,
                capture_errors,
                follow_redirects,
                integrity,
                record_sha256,
                authorization_env,
                cache_only,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: Vec::new().into(),
            outputs: vec![destination.to_owned()],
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
            identifier: Some(identifier.unwrap_or_else(|| format!("fetch_response:{destination}"))),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Observe {}",
                    destination.rsplit('/').next().unwrap_or(destination)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        });
        Ok(NoneType)
    }
}
