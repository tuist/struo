//! Committed toolchain facts records: reading and checking them against their
//! `toolchain(...)` instance, independently of the family that reads
//! them.
//!
//! Callers pass the function that reads files, so analysis can record each
//! read as an observation while the CLI reads the files directly.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{Map, Value as JsonValue};
use sha2::Digest as _;

use crate::ToolchainInstance;

/// Record formats this Struo reads and writes.
pub const TOOLCHAIN_FACTS_FORMAT: u64 = 1;

/// Reads one file, returning `None` when it does not exist.
pub(crate) type ReadFile<'a> = &'a mut dyn FnMut(&Path) -> Result<Option<Vec<u8>>>;

/// JSON with object keys sorted at every level and no whitespace.
///
/// Digests are computed over this encoding, so they do not depend on how a
/// file was formatted, its line endings, or whether `serde_json` keeps
/// insertion order in the build that computes them.
#[must_use]
pub fn canonical_json(value: &JsonValue) -> Vec<u8> {
    fn sorted(value: &JsonValue) -> JsonValue {
        match value {
            JsonValue::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                JsonValue::Object(
                    entries
                        .into_iter()
                        .map(|(key, value)| (key.clone(), sorted(value)))
                        .collect(),
                )
            }
            JsonValue::Array(items) => JsonValue::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_vec(&sorted(value)).expect("JSON values serialize")
}

/// `sha256:` digest of the canonical JSON of `value`.
#[must_use]
pub fn canonical_sha256(value: &JsonValue) -> String {
    format!(
        "sha256:{}",
        hex::encode(sha2::Sha256::digest(canonical_json(value)))
    )
}

/// The combined evidence digest of one scope, a variant or a component: its
/// evidence format and the digest of each of its roots.
#[must_use]
pub fn evidence_digest(format: &str, roots: &Map<String, JsonValue>) -> String {
    canonical_sha256(&serde_json::json!({"format": format, "roots": roots}))
}

/// Check the evidence of one scope and fill in its combined `digest`.
///
/// The scope lists its roots under `roots`, and `evidence` holds the format,
/// the root-relative `entries`, and under `roots` one digest per root, as the
/// toolchain guard measures it.
pub fn seal_scope_evidence(scope: &mut Map<String, JsonValue>) -> Result<(), String> {
    let digest = checked_evidence_digest(scope)?;
    let evidence = scope
        .get_mut("evidence")
        .and_then(JsonValue::as_object_mut)
        .ok_or("has no `evidence` object")?;
    if let Some(claimed) = evidence.get("digest") {
        if claimed.as_str() != Some(digest.as_str()) {
            return Err(format!(
                "sets evidence `digest` to {claimed}, which does not match its root digests"
            ));
        }
    }
    evidence.insert("digest".into(), digest.into());
    Ok(())
}

/// The guard's view of one scope: each root's locate rule, the evidence
/// entries inside it, and the digest the guard must find there. Fails when
/// the scope's combined digest does not match its root digests.
pub fn scope_guard_roots(
    instance: &str,
    scope: &Map<String, JsonValue>,
) -> Result<Vec<struo_foundation::toolchain_guard::Root>, String> {
    use struo_foundation::toolchain_guard::{Entry, EntryKind, Root};
    let combined = checked_evidence_digest(scope)?;
    let evidence = scope.get("evidence").and_then(JsonValue::as_object);
    if evidence
        .and_then(|evidence| evidence.get("digest"))
        .and_then(JsonValue::as_str)
        != Some(combined.as_str())
    {
        return Err("has an evidence `digest` that does not match its root digests".into());
    }
    let digests = evidence
        .and_then(|evidence| evidence.get("roots"))
        .and_then(JsonValue::as_object);
    let entries = evidence
        .and_then(|evidence| evidence.get("entries"))
        .and_then(JsonValue::as_array);
    let mut roots = Vec::new();
    for (name, rule) in scope
        .get("roots")
        .and_then(JsonValue::as_object)
        .into_iter()
        .flatten()
    {
        let strings = |field: &str| -> Vec<String> {
            rule.get(field)
                .and_then(JsonValue::as_array)
                .into_iter()
                .flatten()
                .filter_map(JsonValue::as_str)
                .map(str::to_string)
                .collect()
        };
        let mut root_entries = Vec::new();
        for entry in entries.into_iter().flatten() {
            if entry.get("root").and_then(JsonValue::as_str) != Some(name.as_str()) {
                continue;
            }
            let kind = match entry.get("kind").and_then(JsonValue::as_str) {
                Some("file") => EntryKind::File,
                Some("glob") => EntryKind::Glob,
                Some("tree") => EntryKind::Tree,
                other => return Err(format!("has an evidence entry of unknown kind {other:?}")),
            };
            let path = entry
                .get("path")
                .and_then(JsonValue::as_str)
                .ok_or("has an evidence entry without a `path`")?;
            root_entries.push(Entry {
                kind,
                path: path.to_string(),
            });
        }
        roots.push(Root {
            instance: instance.to_string(),
            root: name.clone(),
            env: rule
                .get("env")
                .and_then(JsonValue::as_str)
                .map(str::to_string),
            candidates: strings("candidates"),
            within: rule
                .get("within")
                .and_then(JsonValue::as_str)
                .map(|within| struo_foundation::toolchain_guard::Within {
                    root: within.to_string(),
                    path: rule
                        .get("path")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_string(),
                }),
            read: Vec::new(),
            entries: root_entries,
            digest: digests
                .and_then(|digests| digests.get(name))
                .and_then(JsonValue::as_str)
                .map(str::to_string),
            verified: Vec::new(),
        });
    }
    Ok(roots)
}

/// The combined digest a scope's evidence must carry, after checking that
/// it has one digest for each of its roots and entries only inside them.
fn checked_evidence_digest(scope: &Map<String, JsonValue>) -> Result<String, String> {
    let evidence = scope
        .get("evidence")
        .and_then(JsonValue::as_object)
        .ok_or("has no `evidence` object")?;
    let format = evidence
        .get("format")
        .and_then(JsonValue::as_str)
        .ok_or("has no evidence `format`")?;
    if format != struo_foundation::toolchain_guard::EVIDENCE_FORMAT {
        return Err(format!(
            "uses evidence format `{format}`, and this Struo computes `{}`",
            struo_foundation::toolchain_guard::EVIDENCE_FORMAT
        ));
    }
    let names: Vec<&String> = scope
        .get("roots")
        .and_then(JsonValue::as_object)
        .map_or_else(Vec::new, |roots| roots.keys().collect());
    let digests = evidence
        .get("roots")
        .and_then(JsonValue::as_object)
        .ok_or("has no evidence `roots` with a digest for each root")?;
    for name in &names {
        if !digests
            .get(*name)
            .and_then(JsonValue::as_str)
            .is_some_and(|d| d.starts_with("sha256:"))
        {
            return Err(format!("has no evidence digest for root `{name}`"));
        }
    }
    if let Some(extra) = digests.keys().find(|name| !names.contains(name)) {
        return Err(format!(
            "has an evidence digest for `{extra}`, which is not one of its roots"
        ));
    }
    for entry in evidence
        .get("entries")
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
    {
        let root = entry.get("root").and_then(JsonValue::as_str).unwrap_or("");
        if !names.iter().any(|name| *name == root) {
            return Err(format!(
                "has an evidence entry in `{root}`, which is not one of its roots"
            ));
        }
    }
    Ok(evidence_digest(format, digests))
}

/// `sha256:` digest of the canonical JSON of `record` without `skip`.
pub(crate) fn canonical_digest(record: &Map<String, JsonValue>, skip: &str) -> String {
    let mut copy = record.clone();
    copy.remove(skip);
    canonical_sha256(&JsonValue::Object(copy))
}

pub(crate) fn read_instances(
    root: &Path,
    read: ReadFile<'_>,
) -> Result<Option<Vec<ToolchainInstance>>> {
    let manifest = match read(&root.join(crate::STARLARK_BUILD_FILE_NAME))? {
        Some(_) => crate::read_root_manifest(root)?.unwrap_or_default(),
        None => return Ok(None),
    };
    // The caller's reader notes what the answer depends on.
    for file in crate::starlark_manifest::loaded_files(root, None)?.1 {
        read(&root.join(file))?;
    }
    Ok(Some(crate::load_toolchains_toml_str(
        crate::STARLARK_BUILD_FILE_NAME,
        &manifest,
    )?))
}

/// The workspace-relative facts file of every `toolchain(...)`
/// instance and each sidecar file it lists, for copying a workspace's
/// toolchain records. Best effort: a record that does not parse still names
/// itself, and paths that leave the workspace are left out.
pub(crate) fn facts_files(workspace: &Path) -> Vec<PathBuf> {
    let inside = |path: &Path| {
        path.components()
            .all(|component| matches!(component, Component::Normal(_)))
    };
    let mut read = |path: &Path| Ok(std::fs::read(path).ok());
    let Ok(Some(instances)) = read_instances(workspace, &mut read) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for instance in instances {
        let facts = PathBuf::from(&instance.facts);
        let Some(bytes) = inside(&facts)
            .then(|| std::fs::read(workspace.join(&facts)).ok())
            .flatten()
        else {
            continue;
        };
        let dir = facts.parent().unwrap_or(Path::new("")).to_path_buf();
        files.push(facts);
        let record = serde_json::from_slice::<JsonValue>(&bytes).unwrap_or_default();
        for entry in record
            .get("sidecars")
            .and_then(JsonValue::as_array)
            .into_iter()
            .flatten()
        {
            let Some(file) = entry.get("path").and_then(JsonValue::as_str) else {
                continue;
            };
            let sidecar = dir.join(file);
            if Path::new(file).components().count() == 1
                && inside(Path::new(file))
                && workspace.join(&sidecar).is_file()
            {
                files.push(sidecar);
            }
        }
    }
    files
}

/// The refresh command that repairs `instance`.
#[must_use]
pub fn refresh_command(instance: &str) -> String {
    format!("struo edit refresh-toolchain-facts {instance}")
}

pub(crate) fn stale_error(instance: &ToolchainInstance) -> impl Fn(String) -> anyhow::Error + '_ {
    move |reason| {
        anyhow!(
            "toolchain_facts_stale: `toolchain(name = \"{}\")` facts file `{}` {reason}; run `{}` on a machine with the toolchain",
            instance.name,
            instance.facts,
            refresh_command(&instance.name)
        )
    }
}

/// Read the instance's facts file and check everything that does not depend
/// on the reading family: format, digest, family, selector, platforms and
/// components.
pub(crate) fn read_record(
    root: &Path,
    instance: &ToolchainInstance,
    read: ReadFile<'_>,
) -> Result<(PathBuf, Map<String, JsonValue>)> {
    let stale = stale_error(instance);
    let facts_path = root.join(&instance.facts);
    let bytes = read(&facts_path)?.ok_or_else(|| stale("is missing".into()))?;
    let record: Map<String, JsonValue> = match serde_json::from_slice(&bytes) {
        Ok(JsonValue::Object(record)) => record,
        _ => return Err(stale("is not a JSON object".into())),
    };

    match record.get("format").and_then(JsonValue::as_u64) {
        Some(TOOLCHAIN_FACTS_FORMAT) => {}
        Some(newer) if newer > TOOLCHAIN_FACTS_FORMAT => bail!(
            "toolchain_facts_unsupported: `{}` uses record format {newer}, newer than this Struo reads ({TOOLCHAIN_FACTS_FORMAT}); upgrade Struo",
            instance.facts
        ),
        _ => return Err(stale("has no supported `format`".into())),
    }
    let recorded = canonical_digest(&record, "digest");
    if record.get("digest").and_then(JsonValue::as_str) != Some(recorded.as_str()) {
        return Err(stale(
            "does not match its `digest`; it was edited or partially written".into(),
        ));
    }
    if let Some(reason) = instance_mismatch(&record, instance) {
        return Err(stale(reason));
    }
    Ok((facts_path, record))
}

/// Why `record` does not describe `instance`, if it does not.
pub(crate) fn instance_mismatch(
    record: &Map<String, JsonValue>,
    instance: &ToolchainInstance,
) -> Option<String> {
    let field = |name: &str| record.get(name).cloned().unwrap_or(JsonValue::Null);
    if field("family") != JsonValue::String(instance.family.clone()) {
        return Some(format!(
            "describes family {}, not `{}`",
            field("family"),
            instance.family
        ));
    }
    if field("selector") != JsonValue::Object(instance.select.clone()) {
        return Some("was produced for a different `select`".into());
    }
    let platforms: Vec<JsonValue> = instance
        .platforms
        .iter()
        .cloned()
        .map(JsonValue::String)
        .collect();
    if field("platforms") != JsonValue::Array(platforms) {
        return Some("was produced for different `platforms`".into());
    }
    let components = instance
        .components
        .as_ref()
        .map_or(JsonValue::Null, |list| {
            JsonValue::Array(list.iter().cloned().map(JsonValue::String).collect())
        });
    if field("components") != components {
        return Some("was produced for different `components`".into());
    }
    None
}

/// Read every sidecar named by the record, verify it, and return it by name.
pub(crate) fn read_sidecars(
    facts_path: &Path,
    listed: &JsonValue,
    read: ReadFile<'_>,
) -> Result<Map<String, JsonValue>> {
    let mut sidecars = Map::new();
    let entries = match listed {
        JsonValue::Null => return Ok(sidecars),
        JsonValue::Array(entries) => entries,
        _ => bail!("lists `sidecars` that are not an array"),
    };
    let dir = facts_path.parent().unwrap_or(Path::new("."));
    for entry in entries {
        let name = entry.get("name").and_then(JsonValue::as_str);
        let file = entry.get("path").and_then(JsonValue::as_str);
        let digest = entry.get("sha256").and_then(JsonValue::as_str);
        let (Some(name), Some(file), Some(digest)) = (name, file, digest) else {
            bail!("lists a sidecar without `name`, `path` and `sha256`");
        };
        let mut components = Path::new(file).components();
        if !matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(_)), None)
        ) {
            bail!("lists sidecar path `{file}`, which must be a file name beside the record");
        }
        let bytes = read(&dir.join(file))?
            .ok_or_else(|| anyhow!("lists sidecar `{file}`, which is missing"))?;
        let value: JsonValue = serde_json::from_slice(&bytes)
            .with_context(|| format!("sidecar `{file}` is not JSON"))?;
        if canonical_sha256(&value) != digest {
            bail!("lists sidecar `{file}`, whose contents do not match its digest");
        }
        if sidecars.insert(name.to_string(), value).is_some() {
            bail!("lists sidecar name `{name}` twice");
        }
    }
    Ok(sidecars)
}

/// What `struo query toolchain-facts` reports for one instance.
#[derive(Debug, Clone, Serialize)]
pub struct ToolchainFactsStatus {
    pub instance: ToolchainInstance,
    /// `valid`, `missing`, `stale` or `unsupported`.
    pub state: &'static str,
    /// Diagnostic code when the record is not valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Evidence digest of each platform variant.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub evidence: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sidecars: Vec<String>,
}

/// The state of the committed facts of every instance, or of `only`.
///
/// Reads files only. The family schema is not checked here, because only the
/// target kind that reads a record knows which schemas it accepts.
///
/// # Errors
///
/// Fails when the root manifest cannot be read or parsed, or when `only`
/// names no instance.
pub fn toolchain_facts_status(
    workspace: &Path,
    only: Option<&str>,
) -> Result<Vec<ToolchainFactsStatus>> {
    let mut read = |path: &Path| -> Result<Option<Vec<u8>>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading `{}`", path.display())),
        }
    };
    let instances = read_instances(workspace, &mut read)?.unwrap_or_default();
    if let Some(name) = only {
        if !instances.iter().any(|instance| instance.name == name) {
            bail!(
                "no `toolchain(name = \"{name}\")` in struo.star; declared instances: {}",
                names(&instances)
            );
        }
    }
    Ok(instances
        .into_iter()
        .filter(|instance| only.is_none_or(|name| instance.name == name))
        .map(|instance| status(workspace, instance, &mut read))
        .collect())
}

fn names(instances: &[ToolchainInstance]) -> String {
    if instances.is_empty() {
        return "none".into();
    }
    instances
        .iter()
        .map(|instance| instance.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn status(
    workspace: &Path,
    instance: ToolchainInstance,
    read: ReadFile<'_>,
) -> ToolchainFactsStatus {
    let mut status = ToolchainFactsStatus {
        state: "valid",
        code: None,
        message: None,
        repairs: Vec::new(),
        schema: None,
        digest: None,
        evidence: BTreeMap::new(),
        sidecars: Vec::new(),
        instance,
    };
    let result = read_record(workspace, &status.instance, read).and_then(|(path, record)| {
        let listed = record.get("sidecars").cloned().unwrap_or(JsonValue::Null);
        let sidecars = read_sidecars(&path, &listed, read)
            .map_err(|error| stale_error(&status.instance)(error.to_string()))?;
        Ok((record, sidecars))
    });
    match result {
        Ok((record, sidecars)) => {
            let text = |name: &str| {
                record
                    .get(name)
                    .and_then(JsonValue::as_str)
                    .map(str::to_string)
            };
            status.schema = text("schema");
            status.digest = text("digest");
            status.sidecars = sidecars.keys().cloned().collect();
            for (platform, variant) in record
                .get("variants")
                .and_then(JsonValue::as_object)
                .into_iter()
                .flatten()
            {
                if let Some(digest) = variant
                    .pointer("/evidence/digest")
                    .and_then(JsonValue::as_str)
                {
                    status.evidence.insert(platform.clone(), digest.to_string());
                }
            }
        }
        Err(error) => {
            let message = error.to_string();
            let code = message
                .split_once(':')
                .map_or("toolchain_facts_stale", |(code, _)| code);
            status.state = match code {
                "toolchain_facts_unsupported" => "unsupported",
                _ if !workspace.join(&status.instance.facts).exists() => "missing",
                _ => "stale",
            };
            status.repairs.push(if status.state == "unsupported" {
                "upgrade Struo".to_string()
            } else {
                format!(
                    "run `{}` on a machine with the toolchain",
                    refresh_command(&status.instance.name)
                )
            });
            status.code = Some(code.to_string());
            status.message = Some(message);
        }
    }
    status
}
