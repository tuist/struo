use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use struo_cas::Digest;
use struo_frontend::{Diagnostic, TriggerSpec};

use super::storage;

const SCHEMA: &str = "struo.trigger_activation.v1";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Activation {
    schema: String,
    repository: String,
    pub generation: String,
    pub revision: String,
    manifest_digest: String,
    pub triggers: Vec<TriggerSpec>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Observation {
    pub event: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub revision: String,
    /// The revision the change starts from, such as a change request's base.
    /// Affected invocations compare it with `revision`; without it they run
    /// every test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl Observation {
    /// Reads an event and rejects one no trigger could ever name.
    pub(crate) fn parse(event: Value) -> Result<Self> {
        let observation: Self = serde_json::from_value(event).context("parsing ref observation")?;
        if !struo_frontend::TRIGGER_EVENTS.contains(&observation.event.as_str()) {
            bail!(
                "unknown event `{}`; use one of: {}",
                observation.event,
                struo_frontend::TRIGGER_EVENTS.join(", ")
            );
        }
        Ok(observation)
    }

    /// Why this event does not start what `on` declares, or `None` when it
    /// does.
    pub(crate) fn mismatch(&self, on: &struo_frontend::TriggerOn) -> Option<String> {
        if on.event != self.event {
            return Some(format!("starts on {}, not {}", on.event, self.event));
        }
        let matches = on
            .refs
            .iter()
            .any(|pattern| struo_frontend::ref_matches(pattern, &self.reference));
        (!matches).then(|| format!("{} matches none of: {}", self.reference, on.refs.join(", ")))
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Selection {
    schema: &'static str,
    mode: &'static str,
    pub contract_generation: String,
    pub definition_revision: String,
    pub observation: Observation,
    pub trigger: TriggerSpec,
}

pub(crate) fn activate(workspace: &Path, revision: &str) -> Result<Value> {
    let mut lock = storage::lock(workspace)?;
    let _guard = lock
        .try_write()
        .context("another trigger operation owns this workspace")?;
    let repository = storage::repository(workspace)?;
    storage::revision(workspace, revision)?;
    let source = manifest_at(workspace, revision)?;
    let triggers =
        struo_frontend::load_triggers_toml_str("struo.toml", std::str::from_utf8(&source)?)
            .map_err(declarations_error)?;
    let activation = Activation {
        schema: SCHEMA.to_string(),
        repository,
        generation: uuid::Uuid::now_v7().to_string(),
        revision: revision.to_string(),
        manifest_digest: Digest::of_bytes(&source).to_string(),
        triggers,
    };
    storage::atomic_write(
        &workspace.join(".struo/triggers/activation.json"),
        &serde_json::to_vec(&activation)?,
    )?;
    tracing::info!(definition_revision = revision, generation = %activation.generation, triggers = activation.triggers.len(), "activated local trigger registration");
    Ok(json!({"activated": true, "activation": activation}))
}

/// The root manifest as committed at `revision`. A root `struo.star` is
/// evaluated against the `.star` files of that revision, so the triggers it
/// loads from other files are the committed ones too.
fn manifest_at(workspace: &Path, revision: &str) -> Result<Vec<u8>> {
    let files = storage::git(workspace, &["ls-tree", "-r", "-z", "--name-only", revision])?;
    let starlark = files.split('\0').filter(|path| {
        Path::new(path)
            .extension()
            .is_some_and(|extension| extension == "star")
    });
    if !files
        .split('\0')
        .any(|path| path == struo_frontend::STARLARK_BUILD_FILE_NAME)
    {
        let source = storage::git(workspace, &["show", &format!("{revision}:struo.toml")])?;
        return storage::read_bounded(source.as_bytes());
    }
    let tree = tempfile::tempdir().context("creating a directory for the committed manifest")?;
    for path in starlark {
        let source = storage::git(workspace, &["show", &format!("{revision}:{path}")])?;
        let source = storage::read_bounded(source.as_bytes())?;
        let destination = tree.path().join(path);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(destination, source)?;
    }
    let manifest = struo_frontend::read_root_manifest(tree.path())
        .with_context(|| format!("evaluating struo.star at {revision}"))?
        .unwrap_or_default();
    Ok(manifest.into_bytes())
}

pub(super) fn load(workspace: &Path) -> Result<Option<Activation>> {
    let path = workspace.join(".struo/triggers/activation.json");
    let raw = match storage::read(&path) {
        Ok(raw) => raw,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok(None)
        }
        Err(error) => return Err(error),
    };
    let activation: Activation =
        serde_json::from_slice(&raw).context("reading trigger activation")?;
    if activation.schema != SCHEMA
        || Path::new(&activation.repository) != workspace.canonicalize()?
    {
        return Err(failure(
            "trigger_activation_mismatch",
            "trigger activation belongs to a different repository or schema",
            "Activate a trusted full definition revision in this checkout",
        ));
    }
    let diagnostics = struo_frontend::validate_triggers(&activation.triggers);
    if !diagnostics.is_empty() {
        return Err(declarations_error(diagnostics));
    }
    Ok(Some(activation))
}

pub(crate) fn plan(workspace: &Path, id: &str, event: Value) -> Result<Value> {
    Ok(serde_json::to_value(select(workspace, id, event)?)?)
}

pub(super) fn select(workspace: &Path, id: &str, event: Value) -> Result<Selection> {
    storage::repository(workspace)?;
    let activation = load(workspace)?.ok_or_else(|| {
        failure(
            "trigger_not_activated",
            "no trigger definitions have been activated",
            "Run struo edit activate-triggers --revision <trusted full commit object id>",
        )
    })?;
    let trigger = activation.triggers.into_iter().find(|trigger| trigger.id == id)
        .ok_or_else(|| failure("trigger_not_found", format!("activated registration has no trigger `{id}`"), "Use struo query triggers to find activated ids, or explicitly activate a new definition revision"))?;
    let observation: Observation =
        serde_json::from_value(event).context("parsing ref observation")?;
    if observation.mismatch(&trigger.on).is_some() {
        return Err(failure(
            "trigger_event_mismatch",
            "observation does not match the activated trigger",
            format!(
                "Use event {} and one of: {}",
                trigger.on.event,
                trigger.on.refs.join(", ")
            ),
        ));
    }
    storage::revision(workspace, &observation.revision)?;
    if let Some(base) = &observation.base {
        storage::revision(workspace, base)?;
    }
    Ok(Selection {
        schema: "struo.trigger_selection.v1",
        mode: "simulation",
        contract_generation: activation.generation,
        definition_revision: activation.revision,
        observation,
        trigger,
    })
}

pub(super) fn failure(
    code: &str,
    message: impl Into<String>,
    repair: impl Into<String>,
) -> anyhow::Error {
    struo_frontend::analysis::AnalysisFailure {
        diagnostic: Diagnostic::new(code, message)
            .with_attribute("trigger")
            .with_repair(repair),
    }
    .into()
}

fn declarations_error(diagnostics: Vec<Diagnostic>) -> anyhow::Error {
    // The public CLI error envelope carries one primary diagnostic.
    struo_frontend::analysis::AnalysisFailure {
        diagnostic: diagnostics
            .into_iter()
            .next()
            .expect("invalid declarations have a diagnostic"),
    }
    .into()
}
