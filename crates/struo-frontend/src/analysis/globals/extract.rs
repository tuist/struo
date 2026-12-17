use std::collections::BTreeMap;

use anyhow::anyhow;
use starlark::environment::GlobalsBuilder;
use starlark::starlark_module;
use starlark::values::none::NoneType;
use starlark::values::Value;

use crate::analysis::presentation::{record_action, unpack_presentation, unpack_source_files};
use crate::analysis::store::{analysis_active, DeclaredAction, DeclaredActionOperation};

#[starlark_module]
pub(super) fn extract_globals(builder: &mut GlobalsBuilder) {
    /// Extract a workspace archive, including an archive produced by an
    /// earlier action. Its bytes are ordinary declared inputs.
    #[allow(clippy::too_many_arguments)]
    fn extract_archive<'v>(
        #[starlark(require = named)] source: &str,
        #[starlark(require = named)] destination: &str,
        #[starlark(require = named)] format: &str,
        #[starlark(require = named)] strip_components: Option<i32>,
        #[starlark(require = named)] identifier: Option<String>,
        #[starlark(require = named)] presentation: Option<Value<'v>>,
        #[starlark(require = named)] display_name: Option<String>,
        #[starlark(require = named)] source_files: Option<Value<'v>>,
    ) -> anyhow::Result<NoneType> {
        if !analysis_active() {
            return Ok(NoneType);
        }
        let format = match format {
            "zip" => struo_core::ExtractFormat::Zip,
            "tar" => struo_core::ExtractFormat::Tar,
            "tar.gz" => struo_core::ExtractFormat::TarGz,
            _ => {
                return Err(anyhow!(
                    "extract_archive format must be zip, tar, or tar.gz"
                ))
            }
        };
        let strip_components = u32::try_from(strip_components.unwrap_or(0))
            .map_err(|_| anyhow!("extract_archive strip_components must not be negative"))?;
        record_action(DeclaredAction {
            input_discovery: None,
            ready_outputs: Vec::new(),
            presentation: unpack_presentation(presentation),
            history: None,
            resources: struo_core::ResourceRequest::default(),
            local_state: None,
            operation: Some(DeclaredActionOperation::ExtractArchive {
                source: source.to_string(),
                destination: destination.to_string(),
                format,
                strip_components,
            }),
            argv: Vec::new().into(),
            arg_files: Vec::new(),
            inputs: vec![source.to_string()].into(),
            outputs: vec![destination.to_string()],
            stdout: None,
            stderr: None,
            clean_paths: Vec::new(),
            create_dirs: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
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
            untracked_entries: Vec::new(),
            toolchain_identity: None,
            toolchain: None,
            identifier: Some(
                identifier.unwrap_or_else(|| format!("extract_archive:{destination}")),
            ),
            display_name: display_name.or_else(|| {
                Some(format!(
                    "Extract {}",
                    source.rsplit('/').next().unwrap_or(source)
                ))
            }),
            source_files: unpack_source_files(source_files)?,
        });
        Ok(NoneType)
    }
}
