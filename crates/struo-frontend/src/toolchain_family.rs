//! Evaluating a `toolchain_family(...)` declaration to refresh one instance:
//! which roots to measure, which measured installation to accept, and the
//! record its producer computes from the files the guard read there.
//!
//! Nothing here knows what any family means. The declaration names its
//! roots, evidence and readable files; the family's `accepts` and
//! `producer` functions decide everything else.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value as JsonValue};
use starlark::environment::{FrozenModule, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::Value;
use struo_foundation::toolchain_guard::{
    placeholder, root_digest, survey, Candidate, DigestRequest, Entry, EntryKind, Manifest,
    MeasuredRoot, Root, Within, EVIDENCE_FORMAT, PROTOCOL,
};

use crate::ToolchainInstance;

/// Why a refresh could not produce a record, in the shared diagnostic shape.
#[derive(Debug)]
pub struct FamilyFailure {
    pub code: &'static str,
    pub message: String,
    pub repairs: Vec<String>,
}

impl FamilyFailure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            repairs: Vec::new(),
        }
    }

    fn invalid(family: &str, message: impl std::fmt::Display) -> Self {
        Self::new(
            "toolchain_family_invalid",
            format!("toolchain family `{family}` {message}"),
        )
    }
}

/// A command a family runs on the accepted installation, for facts that need
/// a tool's output and not only its files.
///
/// It runs under the toolchain guard against the evidence the refresh
/// accepted, so a worker with other bytes rejects it instead of mixing
/// installations into one record. It reads no workspace inputs, may not
/// reach the network, and gets a scratch `HOME` and `TMPDIR`, so its result
/// depends only on the installation and can be cached under that evidence.
#[derive(Debug, Clone)]
pub struct ProducerAction {
    /// The `toolchain(...)` instance being refreshed.
    pub instance: String,
    /// The family's name for it, which keys its output for the producer.
    pub name: String,
    /// The command, where each root is spelled as its placeholder.
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Rewrite each host spelling of a root in its output to the root's
    /// placeholder instead of failing.
    pub normalize: bool,
    /// What the guard checks: every root of the instance with its accepted
    /// evidence, the family's `action_env`, and scratch directories. The
    /// runner adds the output.
    pub manifest: Manifest,
}

/// Runs producer actions where the refresh measured the installation, or on
/// any worker whose installation has the same evidence.
pub trait ProducerRunner {
    /// Each action's standard output, in order.
    fn run(&self, actions: &[ProducerAction]) -> Result<Vec<String>, FamilyFailure>;
}

/// A runner for refreshes whose families declare no producer actions.
pub struct NoProducerActions;

impl ProducerRunner for NoProducerActions {
    fn run(&self, actions: &[ProducerAction]) -> Result<Vec<String>, FamilyFailure> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        Err(FamilyFailure::new(
            "toolchain_guard_unavailable",
            "this refresh cannot run producer actions",
        ))
    }
}

/// The record fields a producer computed, before commit adds the fields
/// that come from the instance.
pub struct ProducedFacts {
    pub record: Map<String, JsonValue>,
    pub sidecars: Vec<(String, JsonValue)>,
}

/// The execution platform of this host, in the `[toolchains]` vocabulary.
#[must_use]
pub fn host_toolchain_platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x86_64",
        ("macos", "aarch64") => "macos-arm64",
        ("macos", "x86_64") => "macos-x86_64",
        ("windows", "aarch64") => "windows-arm64",
        ("windows", "x86_64") => "windows-x86_64",
        _ => return None,
    })
}

/// Where a refresh measures installations: this host, or a worker of an
/// executor. Every call must describe the same machine.
pub trait InstallationProbe {
    /// The execution platform measured, in the `[toolchains]` vocabulary.
    fn platform(&self) -> Option<&str>;
    /// How messages name the machine, such as `this host`.
    fn place(&self) -> String;
    /// Every candidate of every root, with the files each root reads, and
    /// no digests.
    fn survey(&self, roots: &[Root]) -> Result<Vec<MeasuredRoot>, String>;
    /// The evidence digest of each installation, in order.
    fn digest(&self, installations: &[DigestRequest]) -> Result<Vec<String>, String>;
}

/// Measures installations on the host this process runs on.
pub struct HostProbe;

impl InstallationProbe for HostProbe {
    fn platform(&self) -> Option<&str> {
        host_toolchain_platform()
    }

    fn place(&self) -> String {
        "this host".into()
    }

    fn survey(&self, roots: &[Root]) -> Result<Vec<MeasuredRoot>, String> {
        survey(roots).map_err(|error| error.to_string())
    }

    fn digest(&self, installations: &[DigestRequest]) -> Result<Vec<String>, String> {
        installations
            .iter()
            .map(|install| {
                root_digest(&install.real, &install.entries)
                    .map_err(|error| format!("digesting `{}`: {error}", install.real.display()))
            })
            .collect()
    }
}

/// One instance's family declaration, ready to measure and produce.
pub struct FamilyRefresh {
    module: FrozenModule,
    export: String,
    family: String,
    declaration: Map<String, JsonValue>,
    components: Vec<String>,
    instance: ToolchainInstance,
}

/// A scope of the record: the variant itself or one component.
struct Scope<'a> {
    component: Option<&'a str>,
    fields: &'a Map<String, JsonValue>,
}

impl FamilyRefresh {
    /// Find the family `instance` names among the workspace's modules.
    #[allow(clippy::too_many_lines)]
    pub fn load(workspace: &Path, instance: &ToolchainInstance) -> Result<Self, FamilyFailure> {
        let failed = |error: String| FamilyFailure::new("toolchain_family_failed", error);
        let source = crate::modules::combined_module_source_for_workspace_recorded(
            workspace,
            &mut crate::LoadingInputs::default(),
        )
        .map_err(|error| failed(error.to_string()))?;
        let module = Module::with_temp_heap(|module| {
            let ast = AstModule::parse(
                crate::modules::COMBINED_MODULE_PATH,
                source.to_string(),
                &Dialect::Standard,
            )
            .map_err(|error| anyhow::anyhow!("{error}"))?;
            let mut eval = Evaluator::new(&module);
            eval.eval_module(ast, &crate::analysis::globals_for_prelude())
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            drop(eval);
            module
                .freeze()
                .map_err(|error| anyhow::anyhow!("{error:?}"))
        })
        .map_err(|error| failed(error.to_string()))?;
        let mut known = Vec::new();
        let mut found = None;
        for name in module.names() {
            let Ok(value) = module.get(name.as_str()) else {
                continue;
            };
            let value = value.value();
            if name.as_str().starts_with('_') || !crate::modules::is_toolchain_family_value(value) {
                continue;
            }
            let dict = DictRef::from_value(value).expect("family values are dicts");
            let family = dict
                .get_str("name")
                .and_then(Value::unpack_str)
                .unwrap_or_default()
                .to_string();
            if family == instance.family {
                let mut declaration = Map::new();
                for key in [
                    "schema",
                    "roots",
                    "evidence",
                    "read",
                    "components",
                    "default_components",
                    "action_env",
                ] {
                    let field = dict
                        .get_str(key)
                        .map_or(Ok(JsonValue::Null), Value::to_json_value);
                    declaration.insert(
                        key.into(),
                        field.map_err(|error| {
                            FamilyFailure::invalid(&family, format!("field `{key}`: {error}"))
                        })?,
                    );
                }
                found = Some((name.as_str().to_string(), declaration));
            }
            known.push(family);
        }
        let Some((export, declaration)) = found else {
            known.sort();
            let mut failure = FamilyFailure::new(
                "toolchain_family_unknown",
                format!(
                    "no module declares toolchain family `{}`; known families: {}",
                    instance.family,
                    if known.is_empty() {
                        "none".into()
                    } else {
                        known.join(", ")
                    }
                ),
            );
            failure.repairs.push(format!(
                "set `family` in `toolchain(name = \"{}\")` to one of the known families",
                instance.name
            ));
            return Err(failure);
        };
        let components = match &instance.components {
            Some(listed) => listed.clone(),
            None => strings(declaration.get("default_components")),
        };
        let declared = object(declaration.get("components"));
        if let Some(unknown) = components.iter().find(|c| !declared.contains_key(*c)) {
            let mut names: Vec<_> = declared.keys().cloned().collect();
            names.sort();
            let mut failure = FamilyFailure::new(
                "toolchain_component_unknown",
                format!(
                    "toolchain family `{}` has no component `{unknown}`; its components are: {}",
                    instance.family,
                    names.join(", ")
                ),
            );
            failure.repairs.push(format!(
                "remove `{unknown}` from `components` in `toolchain(name = \"{}\")`",
                instance.name
            ));
            return Err(failure);
        }
        Ok(Self {
            module,
            export,
            family: instance.family.clone(),
            declaration,
            components,
            instance: instance.clone(),
        })
    }

    fn scopes(&self) -> Vec<Scope<'_>> {
        let components = object(self.declaration.get("components"));
        std::iter::once(Scope {
            component: None,
            fields: &self.declaration,
        })
        .chain(self.components.iter().filter_map(|name| {
            components
                .get(name)
                .and_then(JsonValue::as_object)
                .map(|fields| Scope {
                    component: Some(name.as_str()),
                    fields,
                })
        }))
        .collect()
    }

    /// Every root to measure, each after the root it lies inside, with its
    /// evidence entries and the files the family reads there.
    pub fn roots(&self) -> Result<Vec<Root>, FamilyFailure> {
        let mut roots: Vec<Root> = Vec::new();
        for scope in self.scopes() {
            let evidence = object(scope.fields.get("evidence"));
            let read = object(scope.fields.get("read"));
            for (name, rule) in object(scope.fields.get("roots")) {
                if roots.iter().any(|root| root.root == *name) {
                    return Err(FamilyFailure::invalid(
                        &self.family,
                        format!("declares root `{name}` more than once"),
                    ));
                }
                let entries = entries(evidence.get(name))
                    .map_err(|error| FamilyFailure::invalid(&self.family, error))?;
                let read = strings(read.get(name));
                if let Some(path) = read.iter().find(|path| !covered(&entries, path)) {
                    return Err(FamilyFailure::invalid(
                        &self.family,
                        format!(
                            "reads `{path}` in root `{name}`, which its evidence does not cover"
                        ),
                    ));
                }
                roots.push(Root {
                    instance: self.instance.name.clone(),
                    root: name.clone(),
                    env: rule.get("env").and_then(JsonValue::as_str).map(Into::into),
                    within: rule
                        .get("within")
                        .and_then(JsonValue::as_str)
                        .map(|root| Within {
                            root: root.into(),
                            path: rule
                                .get("path")
                                .and_then(JsonValue::as_str)
                                .unwrap_or_default()
                                .into(),
                        }),
                    candidates: strings(rule.get("candidates")),
                    entries,
                    digest: None,
                    verified: Vec::new(),
                    read,
                });
            }
        }
        let mut ordered: Vec<Root> = Vec::with_capacity(roots.len());
        while !roots.is_empty() {
            let Some(next) = roots.iter().position(|root| {
                root.within
                    .as_ref()
                    .is_none_or(|within| ordered.iter().any(|parent| parent.root == within.root))
            }) else {
                return Err(FamilyFailure::invalid(
                    &self.family,
                    format!(
                        "locates root `{}` within a root it does not declare, or within itself",
                        roots[0].root
                    ),
                ));
            };
            ordered.push(roots.remove(next));
        }
        Ok(ordered)
    }

    /// Find the installations `probe` sees, accept one, hash its evidence
    /// there, run the family's producer actions with `runner`, and evaluate
    /// the producer over the files read there and the actions' outputs.
    pub fn produce(
        &self,
        probe: &dyn InstallationProbe,
        runner: &dyn ProducerRunner,
    ) -> Result<ProducedFacts, FamilyFailure> {
        let platform = self.platform(probe)?;
        let roots = self.roots()?;
        let place = probe.place();
        let guard_error = |message: String| FamilyFailure::new("toolchain_guard_error", message);
        let surveyed = probe.survey(&roots).map_err(|error| {
            guard_error(format!(
                "locating `{}` on {place}: {error}",
                self.instance.name
            ))
        })?;
        let mut accepted = self.accept(&roots, &surveyed, &place)?;
        let requests: Vec<DigestRequest> = roots
            .iter()
            .map(|root| DigestRequest {
                real: accepted[&root.root].real.clone(),
                entries: root.entries.clone(),
            })
            .collect();
        let digests = probe
            .digest(&requests)
            .map_err(|error| guard_error(format!("{error} on {place}")))?;
        if digests.len() != roots.len() {
            return Err(guard_error(format!(
                "{place} returned {} digests for {} roots",
                digests.len(),
                roots.len()
            )));
        }
        for (root, digest) in roots.iter().zip(digests) {
            accepted
                .get_mut(&root.root)
                .expect("every root is accepted")
                .digest = digest;
        }
        let files: Map<String, JsonValue> = accepted
            .iter()
            .map(|(root, candidate)| (root.clone(), json!(candidate.files)))
            .collect();
        let selector = JsonValue::Object(self.instance.select.clone());
        let paths: Map<String, JsonValue> = roots
            .iter()
            .map(|root| {
                (
                    root.root.clone(),
                    placeholder(&self.instance.name, &root.root).into(),
                )
            })
            .collect();
        let mut installation =
            json!({"files": files, "components": self.components, "paths": paths});
        let actions = self.actions(&selector, &installation, &roots, &accepted, &platform)?;
        let outputs = runner.run(&actions)?;
        installation["outputs"] = actions
            .iter()
            .zip(outputs)
            .map(|(action, output)| (action.name.clone(), JsonValue::String(output)))
            .collect::<Map<_, _>>()
            .into();
        let produced = self.call("producer", &[&selector, &installation])?;
        self.assemble(&produced, &accepted, &platform)
    }

    /// The record around what the producer returned: each scope's roots,
    /// evidence and digests, the producer's fields, and the sidecars.
    fn assemble(
        &self,
        produced: &JsonValue,
        accepted: &BTreeMap<String, Candidate>,
        platform: &str,
    ) -> Result<ProducedFacts, FamilyFailure> {
        let produced = produced.as_object().ok_or_else(|| {
            FamilyFailure::invalid(&self.family, "producer must return a dict with a `record`")
        })?;
        let component_records = object(produced.get("components"));
        let mut variant = Map::new();
        let mut components = Map::new();
        for scope in self.scopes() {
            let mut fields = Map::new();
            let roots = object(scope.fields.get("roots"));
            let mut listed = Vec::new();
            let mut digests = Map::new();
            for name in roots.keys() {
                for entry in object(scope.fields.get("evidence"))
                    .get(name)
                    .and_then(JsonValue::as_array)
                    .into_iter()
                    .flatten()
                {
                    let mut entry = entry.as_object().cloned().unwrap_or_default();
                    entry.insert("root".into(), name.clone().into());
                    listed.push(JsonValue::Object(entry));
                }
                digests.insert(name.clone(), accepted[name].digest.clone().into());
            }
            listed.sort_by_key(ToString::to_string);
            fields.insert("roots".into(), JsonValue::Object(roots.clone()));
            fields.insert(
                "evidence".into(),
                json!({"format": EVIDENCE_FORMAT, "entries": listed, "roots": digests}),
            );
            match scope.component {
                None => {
                    fields.insert(
                        "record".into(),
                        produced.get("record").cloned().unwrap_or(json!({})),
                    );
                    if let Some(env) = self.declaration.get("action_env").filter(|v| !v.is_null()) {
                        fields.insert("action_env".into(), env.clone());
                    }
                    variant = fields;
                }
                Some(name) => {
                    fields.insert(
                        "record".into(),
                        component_records.get(name).cloned().unwrap_or(json!({})),
                    );
                    components.insert(name.into(), JsonValue::Object(fields));
                }
            }
        }
        if !components.is_empty() {
            variant.insert("components".into(), JsonValue::Object(components));
        }
        let mut record = Map::new();
        record.insert("schema".into(), self.declaration["schema"].clone());
        record.insert("variants".into(), json!({platform: variant}));
        record.insert("depends_on".into(), json!([]));
        Ok(ProducedFacts {
            record,
            sidecars: object(produced.get("sidecars"))
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        })
    }

    /// The producer actions the family's `actions` function declares for
    /// the accepted installation, each guarded against its evidence.
    fn actions(
        &self,
        selector: &JsonValue,
        installation: &JsonValue,
        roots: &[Root],
        accepted: &BTreeMap<String, Candidate>,
        platform: &str,
    ) -> Result<Vec<ProducerAction>, FamilyFailure> {
        if !self.has_function("actions") {
            return Ok(Vec::new());
        }
        let declared = self.call("actions", &[selector, installation])?;
        let invalid = |message: String| FamilyFailure::invalid(&self.family, message);
        let declared = declared.as_object().ok_or_else(|| {
            invalid("`actions` must return a dict of producer_action values".into())
        })?;
        let manifest = Manifest {
            protocol: PROTOCOL,
            roots: roots
                .iter()
                .map(|root| Root {
                    digest: Some(accepted[&root.root].digest.clone()),
                    read: Vec::new(),
                    ..root.clone()
                })
                .collect(),
            action_env: self.action_env(platform)?,
            scratch_tmpdir: true,
            scratch_home: true,
            relocatable: true,
            ..Manifest::default()
        };
        declared
            .iter()
            .map(|(name, action)| {
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
                {
                    return Err(invalid(format!(
                        "names a producer action `{name}`; use lowercase letters, digits and underscores"
                    )));
                }
                let argv = strings(action.get("argv"));
                if argv.is_empty() {
                    return Err(invalid(format!("producer action `{name}` has no argv")));
                }
                Ok(ProducerAction {
                    instance: self.instance.name.clone(),
                    name: name.clone(),
                    argv,
                    env: object(action.get("env"))
                        .iter()
                        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                        .collect(),
                    normalize: action.get("normalize").and_then(JsonValue::as_bool) == Some(true),
                    manifest: manifest.clone(),
                })
            })
            .collect()
    }

    /// The family's `action_env`, with each root-relative entry spelled as a
    /// placeholder and joined with the platform's path separator.
    fn action_env(
        &self,
        platform: &str,
    ) -> Result<BTreeMap<String, Option<String>>, FamilyFailure> {
        let separator = if platform.starts_with("windows-") {
            ";"
        } else {
            ":"
        };
        object(self.declaration.get("action_env"))
            .iter()
            .map(|(name, value)| {
                let rendered = match value {
                    JsonValue::Null => None,
                    JsonValue::Array(entries) => Some(
                        entries
                            .iter()
                            .map(|entry| {
                                let root =
                                    entry.get("root").and_then(JsonValue::as_str).unwrap_or("");
                                let marker = placeholder(&self.instance.name, root);
                                match entry.get("path").and_then(JsonValue::as_str) {
                                    Some(path) if !path.is_empty() => format!("{marker}/{path}"),
                                    _ => marker,
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(separator),
                    ),
                    _ => {
                        return Err(FamilyFailure::invalid(
                            &self.family,
                            format!("has an invalid action_env `{name}`"),
                        ))
                    }
                };
                Ok((name.clone(), rendered))
            })
            .collect()
    }

    fn platform(&self, probe: &dyn InstallationProbe) -> Result<String, FamilyFailure> {
        let measured = probe.platform();
        match measured {
            Some(platform) if self.instance.platforms == [platform] => Ok(platform.to_string()),
            _ => Err(FamilyFailure::new(
                "toolchain_unavailable",
                format!(
                    "refreshing `{}` measures the toolchain on {}, which is `{}`, and the instance lists platforms [{}]; a refresh covers only the platform it measures",
                    self.instance.name,
                    probe.place(),
                    measured.unwrap_or("unknown"),
                    self.instance.platforms.join(", ")
                ),
            )),
        }
    }

    /// One candidate per root: the family's `accepts` picks among roots
    /// with their own locate rules, and a root inside another root follows
    /// the candidate accepted for it.
    fn accept(
        &self,
        roots: &[Root],
        measured: &[MeasuredRoot],
        place: &str,
    ) -> Result<BTreeMap<String, Candidate>, FamilyFailure> {
        let located: Vec<&MeasuredRoot> = measured
            .iter()
            .filter(|measured| {
                roots
                    .iter()
                    .any(|root| root.root == measured.root && root.within.is_none())
            })
            .collect();
        let offered: Map<String, JsonValue> = located
            .iter()
            .map(|root| {
                let candidates: Vec<JsonValue> = root
                    .candidates
                    .iter()
                    .map(|c| json!({"files": c.files}))
                    .collect();
                (root.root.clone(), JsonValue::Array(candidates))
            })
            .collect();
        let chosen = if self.has_function("accepts") {
            let selector = JsonValue::Object(self.instance.select.clone());
            self.call("accepts", &[&selector, &JsonValue::Object(offered.clone())])?
        } else {
            JsonValue::Object(
                offered
                    .keys()
                    .map(|root| (root.clone(), json!(0)))
                    .collect(),
            )
        };
        if let Some(reason) = chosen.as_str() {
            return Err(FamilyFailure::new(
                "toolchain_unavailable",
                format!(
                    "no installation of `{}` on {place} is acceptable: {reason}",
                    self.instance.name
                ),
            ));
        }
        let mut accepted = BTreeMap::new();
        for root in &located {
            let candidate = chosen
                .get(&root.root)
                .and_then(JsonValue::as_u64)
                .and_then(|index| root.candidates.get(usize::try_from(index).ok()?))
                .ok_or_else(|| {
                    FamilyFailure::new(
                        "toolchain_unavailable",
                        format!(
                            "no installation of root `{}` of `{}` was found or accepted on {place}",
                            root.root, self.instance.name
                        ),
                    )
                })?;
            accepted.insert(root.root.clone(), candidate.clone());
        }
        for root in roots {
            let Some(within) = &root.within else { continue };
            let parent = accepted.get(&within.root).map(|c| c.real.clone());
            let candidate = measured
                .iter()
                .find(|m| m.root == root.root)
                .and_then(|m| m.candidates.iter().find(|c| c.within == parent))
                .ok_or_else(|| {
                    FamilyFailure::new(
                        "toolchain_unavailable",
                        format!(
                            "the accepted installation of `{}` has no `{}` at `{}`; install it or remove its component from `toolchain(name = \"{}\")`",
                            self.instance.name, root.root, within.path, self.instance.name
                        ),
                    )
                })?;
            accepted.insert(root.root.clone(), candidate.clone());
        }
        Ok(accepted)
    }

    fn has_function(&self, field: &str) -> bool {
        self.module
            .get(&self.export)
            .ok()
            .and_then(|family| {
                DictRef::from_value(family.value())?
                    .get_str(field)
                    .map(|value| !value.is_none())
            })
            .unwrap_or(false)
    }

    fn call(&self, field: &str, arguments: &[&JsonValue]) -> Result<JsonValue, FamilyFailure> {
        let family = self
            .module
            .get(&self.export)
            .map_err(|error| FamilyFailure::invalid(&self.family, error))?;
        Module::with_temp_heap(|module| {
            let heap = module.heap();
            let family = heap.access_owned_frozen_value(&family);
            let function = DictRef::from_value(family)
                .and_then(|dict| dict.get_str(field))
                .filter(|value| !value.is_none())
                .ok_or_else(|| anyhow::anyhow!("declares no `{field}` function"))?;
            let arguments: Vec<Value> = arguments
                .iter()
                .map(|value| crate::analysis::json_to_value(heap, value))
                .collect();
            let mut eval = Evaluator::new(&module);
            let result = eval
                .eval_function(function, &arguments, &[])
                .map_err(|error| anyhow::anyhow!("`{field}` failed: {error}"))?;
            result.to_json_value()
        })
        .map_err(|error| FamilyFailure::invalid(&self.family, error))
    }
}

fn object(value: Option<&JsonValue>) -> &Map<String, JsonValue> {
    static EMPTY: std::sync::LazyLock<Map<String, JsonValue>> = std::sync::LazyLock::new(Map::new);
    value.and_then(JsonValue::as_object).unwrap_or(&EMPTY)
}

fn strings(value: Option<&JsonValue>) -> Vec<String> {
    value
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect()
}

fn entries(value: Option<&JsonValue>) -> Result<Vec<Entry>, String> {
    value
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .map(|entry| {
            let kind = match entry.get("kind").and_then(JsonValue::as_str) {
                Some("file") => EntryKind::File,
                Some("tree") => EntryKind::Tree,
                Some("glob") => EntryKind::Glob,
                other => return Err(format!("has an evidence entry of unknown kind {other:?}")),
            };
            let path = entry
                .get("path")
                .and_then(JsonValue::as_str)
                .ok_or("has an evidence entry without a `path`")?;
            Ok(Entry {
                kind,
                path: path.into(),
            })
        })
        .collect()
}

fn covered(entries: &[Entry], path: &str) -> bool {
    entries.iter().any(|entry| match entry.kind {
        EntryKind::File => entry.path == path,
        EntryKind::Tree => {
            entry.path.is_empty()
                || entry.path == path
                || path.starts_with(&format!("{}/", entry.path))
        }
        EntryKind::Glob => glob::Pattern::new(&entry.path).is_ok_and(|p| p.matches(path)),
    })
}
