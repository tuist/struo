//! Invocation-scoped build configuration.
//!
//! Parses `--config` overrides, merges them over the workspace-declared
//! configuration, and derives the configuration identity that scopes
//! configured targets. The effective configuration drives dependency
//! selection and Starlark analysis; its digest scopes output directories
//! and build receipts so two invocations with different overrides never
//! share results. When the overrides reproduce the workspace-default
//! configuration the path suffix is empty, keeping output paths
//! byte-identical to invocations that pass no overrides.

use std::path::Path;

use anyhow::{bail, Context, Result};
use struo_cas::Digest;
use struo_frontend::{
    load_workspace_configuration_recorded, BuildConfiguration, ConfigurationOverrides,
    LoadingInputs,
};

mod selection;
pub use selection::LoadedSelection;

/// Number of configuration-digest hex characters folded into an output
/// path segment. Long enough to make collisions between two distinct
/// configurations negligible.
const PATH_DIGEST_HEX_LEN: usize = 16;

/// Recognized `--config` keys.
const KEY_OS: &str = "os";
const KEY_ARCH: &str = "arch";
const KEY_TOKEN: &str = "token";
const KEY_PLATFORM: &str = "platform";

/// The effective configuration for one invocation plus the identity
/// derived from it.
#[derive(Debug, Clone)]
pub struct ResolvedConfiguration {
    pub configuration: BuildConfiguration,
    /// Segment appended after a target id in output and receipt paths.
    /// Empty for the workspace-default configuration.
    pub path_suffix: String,
    pub digest: Digest,
    pub native_targets: Option<Vec<struo_frontend::Target>>,
    pub loading: LoadingInputs,
    pub resolution_observations: Option<struo_frontend::analysis::AnalysisObservations>,
    /// Native seeds loaded only when a loaded target needs one of their
    /// targets.
    pub native_deferred_targets: Vec<struo_frontend::Target>,
    pub execution: Option<struo_core::RemoteExecution>,
    /// The event `struo run --event` runs a target for.
    pub event: Option<serde_json::Value>,
    pub discovery: struo_session::discovery_handoff::DiscoveryHandoff,
    pub selection: Option<std::sync::Arc<selection::LoadedSelection>>,
}

impl ResolvedConfiguration {
    pub fn with_execution(mut self, execution: struo_core::RemoteExecution) -> Result<Self> {
        struo_core::Executor::from_binding(&execution)?;
        let identity = serde_json::to_vec(&(self.digest, &execution))?;
        self.digest = Digest::of_bytes(&identity);
        self.path_suffix = format!("/cfg-{}", &self.digest.to_hex()[..PATH_DIGEST_HEX_LEN]);
        self.execution = Some(execution);
        self.selection = None;
        Ok(self)
    }

    /// The compiler state this build may keep. Remote workers and sandboxes
    /// can't reach it, so their builds use the shareable commands. So does CI,
    /// whose results are worth more to everyone else than to its next build.
    pub(crate) fn local_execution_state(
        &self,
        workspace: &Path,
        sandbox: struo_core::SandboxMode,
    ) -> Result<Option<struo_frontend::LocalExecutionStateConfig>> {
        let config = struo_frontend::load_local_execution_state(workspace)?;
        let local = self
            .execution
            .as_ref()
            .map(struo_core::Executor::from_binding)
            .transpose()?
            .is_none_or(|executor| executor == struo_core::Executor::Local);
        let automatic = cfg!(any(target_os = "linux", target_os = "macos"))
            && !struo_events_client::environment::is_ci();
        Ok(config.filter(|config| {
            local && sandbox == struo_core::SandboxMode::Off && (automatic || !config.automatic)
        }))
    }

    /// Run for `event`. Resolvers may answer differently for each event, so
    /// it is part of the configuration's identity.
    pub fn with_event(mut self, event: serde_json::Value) -> Result<Self> {
        self.digest = Digest::of_bytes(&serde_json::to_vec(&(self.digest, &event))?);
        self.path_suffix = format!("/cfg-{}", &self.digest.to_hex()[..PATH_DIGEST_HEX_LEN]);
        self.event = Some(event);
        self.selection = None;
        Ok(self)
    }

    pub fn workspace_targets_recorded(
        &self,
        workspace: &Path,
    ) -> Result<(Vec<struo_frontend::Target>, LoadingInputs)> {
        let mut loading = self.loading.clone();
        loading.validate_current()?;
        let targets = match &self.native_targets {
            Some(targets) => targets.clone(),
            None => struo_frontend::load_workspace_with_configuration_recorded(
                workspace,
                &self.configuration,
                &mut loading,
            )?,
        };
        Ok((targets, loading))
    }

    pub fn load_graph(&self, workspace: &Path) -> Result<Vec<struo_frontend::GraphTarget>> {
        Ok(self.load_graph_recorded(workspace)?.0)
    }

    pub fn load_graph_with_native_seeds(
        &self,
        workspace: &Path,
    ) -> Result<(
        Vec<struo_frontend::GraphTarget>,
        std::collections::BTreeSet<String>,
    )> {
        if let Some(selection) = self.selected_graph(workspace)? {
            return Ok((selection.graph.clone(), selection.native_seeds.clone()));
        }
        if let Some(seeds) = &self.native_targets {
            let graph = self.load_graph(workspace)?;
            return Ok((
                graph,
                seeds.iter().map(struo_frontend::Target::id).collect(),
            ));
        }
        Ok(struo_frontend::load_graph_workspace_with_native_seeds(
            workspace,
            &self.configuration,
            self.loading.clone(),
        )?)
    }

    pub fn load_graph_recorded(
        &self,
        workspace: &Path,
    ) -> Result<(Vec<struo_frontend::GraphTarget>, LoadingInputs)> {
        let (graph, loading, _) = self.load_graph_with_observations(workspace)?;
        Ok((graph, loading))
    }

    pub fn load_graph_with_observations(
        &self,
        workspace: &Path,
    ) -> Result<(
        Vec<struo_frontend::GraphTarget>,
        LoadingInputs,
        Option<struo_frontend::analysis::AnalysisObservations>,
    )> {
        self.load_graph_with_observations_for_targets(workspace, &[])
    }

    pub fn load_graph_with_observations_for_targets(
        &self,
        workspace: &Path,
        requested_targets: &[String],
    ) -> Result<(
        Vec<struo_frontend::GraphTarget>,
        LoadingInputs,
        Option<struo_frontend::analysis::AnalysisObservations>,
    )> {
        let requested_targets =
            struo_frontend::analysis::canonical_requested_targets(requested_targets);
        if let Some(discovery) = self
            .discovery
            .restore::<super::analysis::DiscoverySnapshot>()?
        {
            discovery.loading.validate_current()?;
            return Ok((discovery.graph, discovery.loading, None));
        }
        if requested_targets.is_empty() {
            if let Some(selection) = self.selected_graph(workspace)? {
                return Ok((
                    selection.graph.clone(),
                    selection
                        .record
                        .loading
                        .clone()
                        .context("missing selection loading evidence")?,
                    Some(selection.record.observations.clone()),
                ));
            }
        }
        let (targets, loading) = self.workspace_targets_recorded(workspace)?;
        let kinds = targets.iter().map(|target| target.kind.clone()).collect();
        let analyzer = struo_frontend::analysis::AnalysisEngine::for_target_kinds_recorded(
            workspace,
            struo_frontend::analysis::AnalysisOptions {
                execution: self.execution.clone(),
                event: self.event.clone(),
                requested_targets,
                ..Default::default()
            },
            &kinds,
            loading.clone(),
        )?
        .with_configuration(self.configuration.clone(), self.path_suffix.clone())
        .with_loading_inputs(Some(loading));
        let (graph, record) = analyzer.load_graph_workspace_from_seeds_recorded(
            workspace,
            targets,
            self.native_deferred_targets.clone(),
        )?;
        let loading = record.loading.context("missing graph loading evidence")?;
        Ok((
            super::analysis::replay_deferred_graph(&analyzer, workspace, graph),
            loading,
            Some(record.observations),
        ))
    }
}

/// Parse repeated `KEY=VALUE` override strings into typed overrides.
///
/// Recognized keys are `os`, `arch`, `token` (repeatable), and `platform`.
/// Any other key names a flag; [`resolve`] checks it against the flags the
/// workspace declares.
pub fn parse_overrides(raw: &[String]) -> Result<ConfigurationOverrides> {
    let mut overrides = ConfigurationOverrides::default();
    for entry in raw {
        let (key, value) = entry
            .split_once('=')
            .with_context(|| format!("--config expects `KEY=VALUE`, got `{entry}`"))?;
        let key = key.trim();
        let value = value.trim();
        if value.is_empty() {
            bail!("--config `{key}` has an empty value");
        }
        match key {
            KEY_OS => overrides.os = Some(value.to_string()),
            KEY_ARCH => overrides.arch = Some(value.to_string()),
            KEY_TOKEN => overrides.tokens.push(value.to_string()),
            KEY_PLATFORM => overrides.platform = Some(value.to_string()),
            flag => overrides.flags.push((flag.to_string(), value.to_string())),
        }
    }
    Ok(overrides)
}

/// Merge invocation overrides over the workspace-declared configuration
/// and derive the identity that scopes configured targets.
pub fn resolve(
    workspace: &Path,
    overrides: &ConfigurationOverrides,
) -> Result<ResolvedConfiguration> {
    let mut loading = LoadingInputs::default();
    let baseline =
        load_workspace_configuration_recorded(workspace, &mut loading).map_err(analysis_error)?;
    let effective = baseline.merged_with(overrides).map_err(analysis_error)?;
    let effective_digest = Digest::of_bytes(&effective.canonical_bytes());
    let baseline_digest = Digest::of_bytes(&baseline.canonical_bytes());
    let path_suffix = if effective_digest == baseline_digest {
        String::new()
    } else {
        format!("/cfg-{}", &effective_digest.to_hex()[..PATH_DIGEST_HEX_LEN])
    };
    tracing::debug!(
        baseline_configuration = %baseline_digest,
        effective_configuration = %effective_digest,
        path_suffix = %path_suffix,
        "resolved invocation configuration"
    );
    Ok(ResolvedConfiguration {
        configuration: effective,
        path_suffix,
        digest: effective_digest,
        native_targets: None,
        loading,
        resolution_observations: None,
        native_deferred_targets: Vec::new(),
        execution: None,
        event: None,
        discovery: struo_session::discovery_handoff::DiscoveryHandoff::default(),
        selection: None,
    })
}

/// `error` with an analysis failure as its own cause, so its message is
/// reported once rather than again as the frame that wraps it.
fn analysis_error(error: struo_frontend::Error) -> anyhow::Error {
    match error {
        struo_frontend::Error::Analysis { source } => anyhow::Error::new(*source),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_os_arch_and_token_overrides() {
        let overrides = parse_overrides(&[
            "os=ios".to_string(),
            "arch=arm64".to_string(),
            "token=release".to_string(),
            "token=simulator".to_string(),
        ])
        .unwrap();
        assert_eq!(overrides.os.as_deref(), Some("ios"));
        assert_eq!(overrides.arch.as_deref(), Some("arm64"));
        assert_eq!(overrides.tokens, vec!["release", "simulator"]);
    }

    #[test]
    fn config_keys_beyond_the_built_in_ones_are_flags_checked_against_the_workspace() {
        let overrides =
            parse_overrides(&["platform=arm".to_string(), "mode=opt".to_string()]).unwrap();
        assert_eq!(overrides.platform.as_deref(), Some("arm"));
        assert_eq!(overrides.flags, [("mode".to_string(), "opt".to_string())]);
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("struo.star"),
            r#"string_flag(
    name = "mode",
    build_setting_default = "fastbuild",
    values = ["fastbuild", "opt"],
)
"#,
        )
        .unwrap();
        let resolve_with = |raw: &[&str]| {
            let raw = raw
                .iter()
                .map(|entry| (*entry).to_string())
                .collect::<Vec<_>>();
            resolve(root.path(), &parse_overrides(&raw).unwrap())
        };
        let unknown = resolve_with(&["modes=opt"]).unwrap_err();
        let failure = struo_frontend::analysis::AnalysisFailure::find(&unknown).unwrap();
        assert_eq!(failure.diagnostic.code, "unknown_configuration_key");
        assert!(
            failure
                .diagnostic
                .message
                .contains("`os`, `arch`, `token`, `platform`, `mode`"),
            "{unknown}"
        );
        let invalid = resolve_with(&["mode=fast"]).unwrap_err();
        assert!(
            invalid.to_string().contains("`fastbuild`, `opt`"),
            "{invalid}"
        );
        let baseline = resolve_with(&[]).unwrap();
        let default = resolve_with(&["mode=fastbuild"]).unwrap();
        let opt = resolve_with(&["mode=opt"]).unwrap();
        assert_eq!(default.digest, baseline.digest);
        assert!(default.path_suffix.is_empty());
        assert_ne!(opt.digest, baseline.digest);
        assert!(opt.path_suffix.starts_with("/cfg-"), "{}", opt.path_suffix);
    }

    #[test]
    fn rejects_config_without_equals() {
        let error = parse_overrides(&["release".to_string()]).unwrap_err();
        assert!(error.to_string().contains("KEY=VALUE"));
    }

    #[test]
    fn rejects_empty_config_value() {
        let error = parse_overrides(&["os=".to_string()]).unwrap_err();
        assert!(error.to_string().contains("empty value"));
    }

    #[test]
    fn configuration_and_target_loading_cannot_mix_manifest_snapshots() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("struo.star");
        std::fs::write(&path, "").unwrap();
        let resolved = resolve(root.path(), &ConfigurationOverrides::default()).unwrap();
        std::fs::write(&path, "# changed after configuration selection\n").unwrap();
        let error = resolved
            .workspace_targets_recorded(root.path())
            .unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");
    }

    #[test]
    fn absent_configuration_cannot_appear_before_target_loading() {
        let root = tempfile::tempdir().unwrap();
        let resolved = resolve(root.path(), &ConfigurationOverrides::default()).unwrap();
        std::fs::write(root.path().join("struo.star"), "").unwrap();
        let error = resolved
            .workspace_targets_recorded(root.path())
            .unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");
    }

    #[test]
    fn execution_environments_isolate_outputs_and_reuse_their_own_configuration() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("struo.star"), "").unwrap();
        let local = resolve(root.path(), &ConfigurationOverrides::default()).unwrap();
        assert!(local.path_suffix.is_empty());
        let mut first = struo_core::RemoteExecution::provider("workers");
        first.executor = Some("docker".into());
        first.environment = Some(format!("sha256:{}", "a".repeat(64)));
        let mut second = first.clone();
        second.environment = Some(format!("sha256:{}", "b".repeat(64)));
        let remote = local.clone().with_execution(first.clone()).unwrap();
        assert_ne!(remote.digest, local.digest);
        assert_ne!(remote.path_suffix, local.path_suffix);
        assert_eq!(
            remote.path_suffix,
            local.clone().with_execution(first).unwrap().path_suffix
        );
        assert_ne!(
            remote.path_suffix,
            local.with_execution(second).unwrap().path_suffix
        );
    }

    #[test]
    fn execution_properties_partition_configuration_identity() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("struo.star"), "").unwrap();
        let local = resolve(root.path(), &ConfigurationOverrides::default()).unwrap();
        let first = struo_core::RemoteExecution::provider("local");
        let mut second = first.clone();
        second
            .properties
            .insert("version".into(), serde_json::json!(2));
        let first = local.clone().with_execution(first).unwrap();
        let second = local.with_execution(second).unwrap();
        assert_ne!(first.digest, second.digest);
        assert_ne!(first.path_suffix, second.path_suffix);
    }
}
