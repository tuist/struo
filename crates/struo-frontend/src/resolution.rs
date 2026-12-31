//! Graph expansion through target-kind-defined resolvers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::analysis::AnalysisEngine;
use crate::error::{Error, Result};
use crate::graph::{graph_target_from_schema, GraphTarget, TargetKindSchema};
use crate::target::{AttrValue, Target};
use crate::target_ref::{normalize_manifest_target, target_id, validate_target_name};

const MAX_EXPANDED_TARGETS: usize = 100_000;
const MAX_RESOLVER_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RESOLVER_FILES_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct ExpandedWorkspaceTargets {
    pub(crate) targets: Vec<Target>,
    pub(crate) diagnostics: BTreeMap<String, Vec<crate::Diagnostic>>,
    pub(crate) deferred: crate::deferred_graph::DeferredExpansions,
    pub(crate) record: ResolutionRecord,
}

/// What resolving a workspace read, so a later invocation can decide whether
/// resolving it again would produce the same answer.
///
/// Deriving a graph from a package manifest is the single most expensive thing
/// an invocation does when there is nothing to build: it runs the package
/// manager's own resolver as a subprocess and turns its answer into thousands
/// of targets. The answer follows from the files listed here and the host state
/// in the ledger, so recording both is what makes reuse decidable.
#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct ResolutionRecord {
    /// One entry per resolver that ran.
    pub resolvers: Vec<ResolverInputs>,
    /// Everything the resolvers learned from outside the workspace.
    pub observations: crate::analysis::AnalysisObservations,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading: Option<crate::LoadingInputs>,
    /// Resolver-owned build plans, keyed by the canonical resolver ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bare_builds: BTreeMap<String, BareBuild>,
}

/// Execution declarations for a selected resolver in a targetless build.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BareBuild {
    pub roots: Vec<String>,
    #[serde(default)]
    pub variants: BTreeMap<String, BareBuildVariant>,
}

/// Attribute changes and ordering prerequisites without new provider edges.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BareBuildVariant {
    pub attrs: BTreeMap<String, AttrValue>,
    pub after: Vec<String>,
}

/// The workspace files one resolver was given, and the patterns that selected
/// them.
///
/// Both are needed: the paths say which files it read, and the patterns say
/// which files it *would* have read, so a file appearing later is recognised as
/// a change to the resolver's input even though it was never read.
#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct ResolverInputs {
    pub package: String,
    pub patterns: Vec<String>,
    pub excludes: Vec<String>,
    pub paths: Vec<String>,
}

impl ResolutionRecord {
    /// Whether any of `changed` could alter what a resolver was given.
    ///
    /// A path counts when it is one of the files a resolver read, or when it
    /// matches a pattern that selects a resolver's inputs. The second case is
    /// what catches a manifest that did not exist last time.
    #[must_use]
    pub fn touched_by(&self, changed: &BTreeSet<String>) -> bool {
        if self
            .loading
            .as_ref()
            .is_some_and(|loading| loading.validate_current().is_err())
        {
            return true;
        }
        self.resolvers.iter().any(|resolver| {
            let prefix = if resolver.package.is_empty() {
                String::new()
            } else {
                format!("{}/", resolver.package)
            };
            let patterns = resolver
                .patterns
                .iter()
                .filter_map(|pattern| glob::Pattern::new(pattern).ok())
                .collect::<Vec<_>>();
            changed.iter().any(|path| {
                if resolver
                    .paths
                    .iter()
                    .any(|input| path == input || path == &format!("{prefix}{input}"))
                {
                    return true;
                }
                let Some(relative) = path.strip_prefix(prefix.as_str()) else {
                    return false;
                };
                patterns.iter().any(|pattern| pattern.matches(relative))
            })
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolvedTargetSet {
    #[serde(default)]
    targets: Vec<ResolvedTargetSpec>,
    #[serde(default)]
    fallback_targets: Vec<ResolvedTargetSpec>,
    roots: Option<Vec<String>>,
    #[serde(default)]
    owner_srcs: Vec<String>,
    #[serde(default)]
    attrs: BTreeMap<String, AttrValue>,
    #[serde(default)]
    deferred: Vec<crate::deferred_graph::DeferredGraph>,
    bare_build: Option<BareBuild>,
    #[serde(default)]
    dependents: Vec<DependentTargets>,
}

/// Which emitted target a dependent uses in place of the resolver's owner,
/// chosen by the value of one of the dependent's attributes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DependentTargets {
    attr: String,
    /// Kinds this applies to; empty means every kind.
    #[serde(default)]
    kinds: Vec<String>,
    targets: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResolvedTargetSpec {
    pub(crate) name: String,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) deps: Vec<String>,
    #[serde(default)]
    pub(crate) dependencies: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub(crate) srcs: Vec<String>,
    #[serde(default)]
    pub(crate) visibility: Vec<String>,
    /// Constraints the configuration leaves unmet, when the resolver already
    /// knows the target is incompatible with it.
    #[serde(default)]
    pub(crate) unmet_compatibility: Vec<String>,
    /// Problems the resolver found with this target, such as a dependency it
    /// may not see. Building, running, or testing the target fails with the
    /// first; the rest of the graph is unaffected.
    #[serde(default)]
    pub(crate) diagnostics: Vec<crate::Diagnostic>,
    #[serde(default)]
    pub(crate) attrs: BTreeMap<String, AttrValue>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn expand_workspace_targets(
    root: &Path,
    targets: Vec<Target>,
    deferred: Vec<Target>,
    schemas: &[TargetKindSchema],
    options: &crate::analysis::AnalysisOptions,
    configuration: &crate::BuildConfiguration,
    loading: Option<crate::LoadingInputs>,
    engine: Option<&AnalysisEngine>,
) -> Result<ExpandedWorkspaceTargets> {
    if let Some(loading) = &loading {
        loading.validate_current()?;
    }
    let mut targets = targets;
    let mut loading = loading;
    let mut ids = targets.iter().map(Target::id).collect::<BTreeSet<_>>();
    if !targets
        .iter()
        .any(|target| target_kind_has_resolver(schemas, &target.kind))
    {
        load_wanted_scripts(root, &mut targets, &mut ids, loading.as_mut())?;
    }
    if targets.len() > MAX_EXPANDED_TARGETS {
        return Err(resolution_error(
            "workspace",
            format!(
                "workspace declares {} targets, exceeding the expansion limit of {MAX_EXPANDED_TARGETS}",
                targets.len()
            ),
        ));
    }
    if !targets
        .iter()
        .any(|target| target_kind_has_resolver(schemas, &target.kind))
    {
        return Ok(ExpandedWorkspaceTargets {
            targets,
            diagnostics: BTreeMap::new(),
            deferred: BTreeMap::new(),
            record: ResolutionRecord {
                loading,
                ..ResolutionRecord::default()
            },
        });
    }
    let mut record = ResolutionRecord {
        loading,
        ..ResolutionRecord::default()
    };
    let mut resolver_loading = record
        .loading
        .as_ref()
        .map(|_| crate::LoadingInputs::default());
    let resolver_kinds = schemas
        .iter()
        .filter(|schema| schema.has_resolver)
        .map(|schema| schema.kind.clone())
        .collect();
    let mut expanded = AnalysisEngine::resolve_workspace_targets(
        root,
        &resolver_kinds,
        options,
        configuration,
        record.loading.as_mut(),
        &mut record.observations,
        engine,
        |resolve| {
            Ok(expand_resolver_targets(
                root,
                targets,
                deferred,
                schemas,
                resolve,
                &mut record.resolvers,
                resolver_loading.as_mut(),
            ))
        },
    )
    .map_err(|source| Error::Eval {
        path: crate::modules::COMBINED_MODULE_PATH.to_string(),
        message: source.to_string(),
    })??;
    expanded.record.resolvers = std::mem::take(&mut record.resolvers);
    expanded.record.observations = std::mem::take(&mut record.observations);
    if let Some((loading, captured)) = record.loading.as_mut().zip(resolver_loading.as_ref()) {
        loading.merge(captured)?;
    }
    if let Some(loading) = &record.loading {
        loading.validate_current()?;
    }
    expanded.record.loading = record.loading;
    Ok(expanded)
}

#[allow(
    clippy::too_many_lines,
    reason = "keep the ordered resolver expansion and its shared state in one pass"
)]
fn expand_resolver_targets<F>(
    root: &Path,
    mut targets: Vec<Target>,
    mut deferred_seeds: Vec<Target>,
    schemas: &[TargetKindSchema],
    resolve: &mut F,
    inputs: &mut Vec<ResolverInputs>,
    mut loading: Option<&mut crate::LoadingInputs>,
) -> Result<ExpandedWorkspaceTargets>
where
    F: FnMut(&GraphTarget, &BTreeMap<String, String>) -> anyhow::Result<Option<serde_json::Value>>
        + ?Sized,
{
    let mut ids = targets.iter().map(Target::id).collect::<BTreeSet<_>>();
    let mut diagnostics = BTreeMap::<String, Vec<crate::Diagnostic>>::new();
    let mut deferred = BTreeMap::new();
    let mut bare_builds = BTreeMap::new();
    let mut loaded_on_demand = BTreeSet::new();
    let mut fallbacks = FallbackTargets::default();
    let mut dependents = BTreeMap::new();
    let mut index = 0;
    loop {
        if index == targets.len()
            && !load_wanted_seeds(
                &mut targets,
                &mut ids,
                &mut deferred_seeds,
                &mut loaded_on_demand,
            )
            && !load_wanted_scripts(root, &mut targets, &mut ids, loading.as_deref_mut())?
        {
            break;
        }
        let target = targets[index].clone();
        if target.unmet_compatibility.is_empty()
            && !deferred.contains_key(&target.id())
            && target_kind_has_resolver(schemas, &target.kind)
        {
            let graph_target = graph_target_from_schema(&target, schemas);
            let owner_diagnostics = validate_resolver_owner(&graph_target, schemas)?;
            if !owner_diagnostics.is_empty() {
                diagnostics
                    .entry(graph_target.label.id)
                    .or_default()
                    .extend(owner_diagnostics);
                index += 1;
                continue;
            }
            let metadata_only = schemas
                .iter()
                .find(|schema| schema.kind == target.kind)
                .is_some_and(|schema| schema.resolver_metadata_only);
            let (files, gathered) = if metadata_only {
                (BTreeMap::new(), ResolverInputs::default())
            } else {
                resolver_files_recorded(root, &target, loading.as_deref_mut())?
            };
            inputs.push(gathered);
            let raw = match resolve(&graph_target, &files) {
                Ok(Some(raw)) => raw,
                Ok(None) => {
                    return Err(resolution_error(&target.id(), "resolver returned no value"));
                }
                Err(source) => {
                    let Some(failure) = actionable_resolver_failure(&source) else {
                        return Err(resolver_failure(&target.id(), &source));
                    };
                    diagnostics
                        .entry(graph_target.label.id)
                        .or_default()
                        .push(failure.diagnostic.clone());
                    index += 1;
                    continue;
                }
            };
            if metadata_only
                && !raw
                    .as_object()
                    .is_some_and(|fields| fields.keys().all(|key| key == "attrs"))
            {
                return Err(resolution_error(
                    &target.id(),
                    "metadata-only resolvers may only return attrs",
                ));
            }
            let ResolvedTargetSet {
                targets: specs,
                fallback_targets,
                roots,
                attrs,
                owner_srcs,
                deferred: requests,
                bare_build,
                dependents: selections,
            } = parse_resolver_output(&target.id(), raw)?;
            let (promised, expansions) = crate::deferred_graph::lower(&target, requests, schemas)?;
            admit_resolver_expansion(&target, specs.len(), &promised, targets.len(), &mut ids)?;
            let emitted_names = specs
                .iter()
                .map(|spec| spec.name.clone())
                .chain(promised.iter().map(|target| target.name.clone()))
                .collect::<BTreeSet<_>>();
            for (id, found) in spec_diagnostics(&target, &specs) {
                diagnostics.entry(id).or_default().extend(found);
            }
            let mut emitted = resolve_emitted_targets(&target, specs, &mut ids)?;
            if let Some(plan) = bare_build {
                bare_builds.insert(
                    target.id(),
                    lower_bare_build(&target, &emitted, schemas, plan)?,
                );
            }
            deferred.extend(expansions);
            emitted.extend(promised);
            fallbacks.collect(&target, fallback_targets, &ids, &deferred_seeds, schemas)?;
            let roots = roots.unwrap_or_else(|| emitted_names.iter().cloned().collect());
            if !selections.is_empty() {
                let selections = resolve_dependents(&target, selections, &mut emitted)?;
                dependents.insert(target.id(), selections);
            }
            merge_owner_inputs(&mut targets[index], roots, owner_srcs, &emitted_names)?;
            merge_owner_attrs(
                &mut targets[index],
                attrs,
                loaded_on_demand.contains(&target.id()),
            )?;
            targets.extend(emitted);
        }
        index += 1;
    }
    select_dependents(&mut targets, &dependents);
    fallbacks.append(&mut targets, &ids);
    Ok(ExpandedWorkspaceTargets {
        targets,
        diagnostics,
        deferred,
        record: ResolutionRecord {
            bare_builds,
            ..ResolutionRecord::default()
        },
    })
}

/// Replaces the names in `selections` with target ids. The selected targets
/// stand in for the owner, so they are visible wherever it is.
fn resolve_dependents(
    owner: &Target,
    mut selections: Vec<DependentTargets>,
    emitted: &mut [Target],
) -> Result<Vec<DependentTargets>> {
    for selection in &mut selections {
        for name in selection.targets.values_mut() {
            let selected = name.strip_prefix("./").unwrap_or(name);
            let Some(target) = emitted.iter_mut().find(|target| target.name == selected) else {
                return Err(resolution_error(
                    &owner.id(),
                    format!("dependents name `{selected}`, which this resolver did not emit"),
                ));
            };
            target.visibility.clone_from(&owner.visibility);
            *name = target.id();
        }
    }
    Ok(selections)
}

/// Points each dependent of a resolver's owner at the emitted target selected
/// for it. Targets the owner emitted keep their edges.
fn select_dependents(targets: &mut [Target], dependents: &BTreeMap<String, Vec<DependentTargets>>) {
    if dependents.is_empty() {
        return;
    }
    for target in targets {
        let kind = &target.kind;
        let attrs = &target.typed_attrs;
        let generated_by = &target.generated_by;
        for dependency in target
            .deps
            .iter_mut()
            .chain(target.dependency_edges.values_mut().flatten())
        {
            let Some(selections) = dependents
                .get(dependency)
                .filter(|_| generated_by.as_ref() != Some(&*dependency))
            else {
                continue;
            };
            let selected = selections
                .iter()
                .filter(|selection| selection.kinds.is_empty() || selection.kinds.contains(kind))
                .find_map(|selection| selection.targets.get(attrs.get(&selection.attr)?.as_str()?));
            if let Some(selected) = selected {
                dependency.clone_from(selected);
            }
        }
    }
}

fn admit_resolver_expansion(
    owner: &Target,
    declared_count: usize,
    promised: &[Target],
    existing_count: usize,
    ids: &mut BTreeSet<String>,
) -> Result<()> {
    if declared_count + promised.len() > MAX_EXPANDED_TARGETS.saturating_sub(existing_count) {
        return Err(resolution_error(
            &owner.id(),
            format!(
                "resolver expansion exceeds the workspace limit of {MAX_EXPANDED_TARGETS} targets"
            ),
        ));
    }
    for target in promised {
        if !ids.insert(target.id()) {
            return Err(resolution_error(
                &owner.id(),
                format!("resolver emitted duplicate target `{}`", target.id()),
            ));
        }
    }
    Ok(())
}

fn lower_bare_build(
    owner: &Target,
    emitted: &[Target],
    schemas: &[TargetKindSchema],
    plan: BareBuild,
) -> Result<BareBuild> {
    let builders = emitted
        .iter()
        .filter(|target| {
            schemas.iter().any(|schema| {
                schema.kind == target.kind && schema.verbs.iter().any(|cap| cap.name == "build")
            })
        })
        .map(|target| (target.name.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let builder = |name: &str| {
        builders.get(name).copied().ok_or_else(|| {
            resolution_error(
                &owner.id(),
                format!(
                    "bare build target `{name}` must be a build target emitted by this resolver"
                ),
            )
        })
    };
    let roots = plan
        .roots
        .iter()
        .map(|name| builder(name).map(Target::id))
        .collect::<Result<Vec<_>>>()?;
    let variants = plan
        .variants
        .into_iter()
        .map(|(name, mut variant)| {
            let mut target = builder(&name)?.clone();
            target.typed_attrs.extend(variant.attrs.clone());
            let graph_target = graph_target_from_schema(&target, schemas);
            if let Some(diagnostic) = validate_resolver_owner(&graph_target, schemas)?
                .into_iter()
                .next()
            {
                return Err(resolution_error(
                    &owner.id(),
                    format!("bare build variant `{name}`: {}", diagnostic.message),
                ));
            }
            variant.after = variant
                .after
                .iter()
                .map(|name| builder(name).map(Target::id))
                .collect::<Result<_>>()?;
            Ok((target.id(), variant))
        })
        .collect::<Result<_>>()?;
    Ok(BareBuild { roots, variants })
}

fn merge_owner_inputs(
    owner: &mut Target,
    roots: Vec<String>,
    sources: Vec<String>,
    emitted_names: &BTreeSet<String>,
) -> Result<()> {
    for root_ref in roots {
        let dependency = resolve_root(&owner.package, &root_ref, emitted_names)
            .map_err(|message| resolution_error(&owner.id(), message))?;
        if !owner.deps.contains(&dependency) {
            owner.deps.push(dependency);
        }
    }
    for source in sources {
        let source = glob::Pattern::escape(&source);
        if !owner.srcs.contains(&source) {
            owner.srcs.push(source);
        }
    }
    Ok(())
}

/// The diagnostics resolver output attaches to its targets, by target id.
fn spec_diagnostics(
    owner: &Target,
    specs: &[ResolvedTargetSpec],
) -> BTreeMap<String, Vec<crate::Diagnostic>> {
    specs
        .iter()
        .filter(|spec| !spec.diagnostics.is_empty())
        .map(|spec| {
            let id = crate::target_ref::target_id(&owner.package, &spec.name);
            let found = spec
                .diagnostics
                .iter()
                .cloned()
                .map(|mut diagnostic| {
                    diagnostic.target = Some(id.clone());
                    diagnostic
                })
                .collect();
            (id, found)
        })
        .collect()
}

fn resolve_emitted_targets(
    owner: &Target,
    specs: Vec<ResolvedTargetSpec>,
    ids: &mut BTreeSet<String>,
) -> Result<Vec<Target>> {
    specs
        .into_iter()
        .map(|spec| {
            let target = resolved_target(owner, spec)?;
            if !ids.insert(target.id()) {
                return Err(resolution_error(
                    &owner.id(),
                    format!("resolver emitted duplicate target `{}`", target.id()),
                ));
            }
            Ok(target)
        })
        .collect()
}

#[derive(Default)]
struct FallbackTargets {
    ids: BTreeSet<String>,
    deferred_ids: Option<BTreeSet<String>>,
    candidates: Vec<Target>,
}

impl FallbackTargets {
    fn collect(
        &mut self,
        owner: &Target,
        specs: Vec<ResolvedTargetSpec>,
        ids: &BTreeSet<String>,
        deferred: &[Target],
        schemas: &[TargetKindSchema],
    ) -> Result<()> {
        if specs.is_empty() {
            return Ok(());
        }
        let deferred_ids = self
            .deferred_ids
            .get_or_insert_with(|| deferred.iter().map(Target::id).collect());
        for spec in specs {
            if !spec.deps.is_empty()
                || !spec.dependencies.is_empty()
                || spec.attrs.contains_key("_affected_deps")
                || schemas
                    .iter()
                    .any(|schema| schema.kind == spec.kind && schema.expands_graph())
            {
                return Err(resolution_error(
                    &owner.id(),
                    format!(
                        "fallback target `{}` must be a leaf without a resolver",
                        spec.name
                    ),
                ));
            }
            let candidate = resolved_target(owner, spec)?;
            let id = candidate.id();
            if self.candidates.len() < MAX_EXPANDED_TARGETS
                && !ids.contains(&id)
                && !deferred_ids.contains(&id)
                && self.ids.insert(id)
            {
                self.candidates.push(candidate);
            }
        }
        Ok(())
    }

    fn append(self, targets: &mut Vec<Target>, ids: &BTreeSet<String>) {
        let remaining = MAX_EXPANDED_TARGETS.saturating_sub(targets.len());
        if remaining != 0 && !self.candidates.is_empty() {
            targets.extend(
                self.candidates
                    .into_iter()
                    .filter(|target| !ids.contains(&target.id()))
                    .take(remaining),
            );
        }
    }
}

/// Add a resolver's attributes to its owner, which must not declare them
/// already. A seed loaded on demand is not part of the invocation, so it keeps
/// no default test roots.
fn merge_owner_attrs(
    owner: &mut Target,
    mut attrs: BTreeMap<String, AttrValue>,
    on_demand: bool,
) -> Result<()> {
    if let Some(name) = attrs
        .keys()
        .find(|name| owner.typed_attrs.contains_key(*name))
    {
        return Err(resolution_error(
            &owner.id(),
            format!(
                "resolver attribute `{name}` conflicts with a value declared by the owner target"
            ),
        ));
    }
    if on_demand {
        attrs.remove("_default_test_roots");
    }
    owner.typed_attrs.extend(attrs);
    Ok(())
}

/// Move into `targets` each deferred seed whose package holds a target that a
/// loaded target depends on, other than the seed itself. Returns whether any
/// seed moved.
fn load_wanted_seeds(
    targets: &mut Vec<Target>,
    ids: &mut BTreeSet<String>,
    deferred: &mut Vec<Target>,
    loaded: &mut BTreeSet<String>,
) -> bool {
    let wanted = targets
        .iter()
        .flat_map(|target| {
            target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
        })
        .filter(|id| !ids.contains(id.as_str()))
        .map(|id| {
            (
                id.rsplit_once('/').map_or("", |(package, _)| package),
                id.as_str(),
            )
        })
        .collect::<Vec<_>>();
    let (load, keep) = std::mem::take(deferred)
        .into_iter()
        .partition::<Vec<_>, _>(|seed| {
            wanted
                .iter()
                .any(|(package, id)| seed.package == *package && seed.id() != *id)
        });
    *deferred = keep;
    let moved = !load.is_empty();
    for seed in load {
        if ids.insert(seed.id()) {
            loaded.insert(seed.id());
            targets.push(seed);
        }
    }
    moved
}

/// Add the target of each script that a loaded target depends on by path, with
/// the scripts it needs in turn. Returns whether any was added.
fn load_wanted_scripts(
    root: &Path,
    targets: &mut Vec<Target>,
    ids: &mut BTreeSet<String>,
    loading: Option<&mut crate::LoadingInputs>,
) -> Result<bool> {
    let mut unrecorded = crate::LoadingInputs::default();
    let loading = loading.unwrap_or(&mut unrecorded);
    let mut wanted = targets
        .iter()
        .flat_map(|target| {
            target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
        })
        .filter(|id| !ids.contains(id.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let before = targets.len();
    while let Some(id) = wanted.pop() {
        if ids.contains(&id) {
            continue;
        }
        if let Some(target) = crate::script_target(root, &id, loading)? {
            wanted.extend(target.deps.iter().cloned());
            ids.insert(id);
            targets.push(target);
        }
    }
    Ok(targets.len() > before)
}

fn target_kind_has_resolver(schemas: &[TargetKindSchema], kind: &str) -> bool {
    schemas
        .iter()
        .find(|schema| schema.kind == kind)
        .is_some_and(|schema| schema.has_resolver)
}

fn validate_resolver_owner(
    target: &GraphTarget,
    schemas: &[TargetKindSchema],
) -> Result<Vec<crate::Diagnostic>> {
    let attrs = serde_json::to_value(&target.attrs).map_err(|source| {
        resolution_error(
            &target.label.id,
            format!("serializing resolver owner attributes: {source}"),
        )
    })?;
    let serde_json::Value::Object(attrs) = attrs else {
        unreachable!("target attributes always serialize as an object");
    };
    let spec = crate::manifest_editor::TargetSpec {
        name: target.label.name.clone(),
        kind: target.kind.clone(),
        deps: target.deps.clone(),
        dependencies: target.dependency_edges.clone(),
        srcs: target.srcs.clone(),
        visibility: target.visibility.clone(),
        target_compatible_with: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs,
    };
    let mut diagnostics = crate::validate_target(&spec, schemas);
    for diagnostic in &mut diagnostics {
        diagnostic.target = Some(target.label.id.clone());
    }
    Ok(diagnostics)
}

fn parse_resolver_output(target: &str, raw: serde_json::Value) -> Result<ResolvedTargetSet> {
    if raw.is_array() {
        serde_json::from_value::<Vec<ResolvedTargetSpec>>(raw)
            .map(|targets| ResolvedTargetSet {
                targets,
                ..ResolvedTargetSet::default()
            })
            .map_err(|source| {
                resolution_error(
                    target,
                    format!("resolver returned an invalid target list: {source}"),
                )
            })
    } else if raw.is_object() {
        serde_json::from_value::<ResolvedTargetSet>(raw).map_err(|source| {
            resolution_error(
                target,
                format!("resolver returned an invalid target set: {source}"),
            )
        })
    } else {
        Err(resolution_error(
            target,
            "resolver must return a target list or a target-set object",
        ))
    }
}

pub(crate) fn deferred_output(
    expansion: &crate::deferred_graph::DeferredExpansion,
    exec_properties: &BTreeMap<String, String>,
    raw: serde_json::Value,
    arguments: Vec<(usize, crate::deferred_graph::DeferredArgs)>,
    schemas: &[TargetKindSchema],
) -> Result<Vec<GraphTarget>> {
    let owner = Target {
        package: expansion.owner.package.clone(),
        name: expansion.owner.name.clone(),
        kind: String::new(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: exec_properties.clone(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };
    let mut set = parse_resolver_output(&owner.id(), raw)?;
    for (index, arguments) in arguments {
        if let Some(request) = set.deferred.get_mut(index) {
            request.args = arguments;
        }
    }
    if set.roots.is_some()
        || !set.attrs.is_empty()
        || set.bare_build.is_some()
        || !set.dependents.is_empty()
    {
        return Err(resolution_error(
            &owner.id(),
            "deferred callbacks cannot change owner roots, attributes, dependents or bare build plans",
        ));
    }
    let (promised, mut deferred) = crate::deferred_graph::lower(&owner, set.deferred, schemas)?;
    if set.targets.len() + promised.len() > MAX_EXPANDED_TARGETS {
        return Err(resolution_error(
            &owner.id(),
            "deferred graph exceeds target limit",
        ));
    }
    let mut found = spec_diagnostics(&owner, &set.targets);
    let mut targets = set
        .targets
        .into_iter()
        .map(|spec| resolved_target(&owner, spec))
        .collect::<Result<Vec<_>>>()?;
    targets.extend(promised);
    let mut ids = BTreeSet::new();
    targets.into_iter().map(|target| {
        if !ids.insert(target.id()) {
            return Err(resolution_error(&owner.id(), format!("duplicate deferred target `{}`", target.id())));
        }
        let mut graph_target = graph_target_from_schema(&target, schemas);
        graph_target.deferred = deferred.remove(&target.id());
        graph_target.diagnostics.extend(found.remove(&target.id()).unwrap_or_default());
        if graph_target.deferred.is_none() && schemas.iter().any(|schema| schema.kind == target.kind && schema.expands_graph()) {
            return Err(resolution_error(&owner.id(), "deferred callbacks must emit concrete targets or further deferred declarations, not load-time resolvers"));
        }
        Ok(graph_target)
    }).collect()
}

pub(crate) fn resolved_target(owner: &Target, spec: ResolvedTargetSpec) -> Result<Target> {
    validate_target_name(&spec.name)
        .map_err(|source| resolution_error(&owner.id(), source.to_string()))?;
    if spec.kind.is_empty() {
        return Err(resolution_error(
            &owner.id(),
            format!("resolver target `{}` has an empty kind", spec.name),
        ));
    }
    let deps = normalize_dependencies(&owner.package, &owner.id(), "deps", spec.deps)?;
    let mut dependency_edges = BTreeMap::new();
    for (role, refs) in spec.dependencies {
        if role == "deps" {
            return Err(resolution_error(
                &owner.id(),
                format!(
                    "resolver target `{}` must use `deps` instead of a named `deps` role",
                    spec.name
                ),
            ));
        }
        dependency_edges.insert(
            role.clone(),
            normalize_dependencies(&owner.package, &owner.id(), &role, refs)?,
        );
    }
    Ok(Target {
        package: owner.package.clone(),
        kind: spec.kind,
        name: spec.name,
        deps,
        dependency_edges,
        srcs: spec.srcs,
        visibility: spec.visibility,
        unmet_compatibility: spec.unmet_compatibility,
        exec_properties: owner.exec_properties.clone(),
        attrs: BTreeMap::new(),
        typed_attrs: spec.attrs,
        // A resolver's own output is never itself resolved further, so it has
        // no resolver inputs to gather.
        resolver_input_exclude: Vec::new(),
        generated_by: Some(owner.id()),
    })
}

fn normalize_dependencies(
    package: &str,
    owner: &str,
    role: &str,
    refs: Vec<String>,
) -> Result<Vec<String>> {
    refs.into_iter()
        .map(|raw| {
            normalize_manifest_target(package, &raw).map_err(|source| {
                resolution_error(
                    owner,
                    format!("resolver dependency role `{role}`: {source}"),
                )
            })
        })
        .collect()
}

fn resolve_root(
    package: &str,
    root_ref: &str,
    emitted_names: &BTreeSet<String>,
) -> std::result::Result<String, String> {
    if emitted_names.contains(root_ref) {
        return Ok(target_id(package, root_ref));
    }
    normalize_manifest_target(package, root_ref).map_err(|source| source.to_string())
}

#[cfg(test)]
fn resolver_files(root: &Path, target: &Target) -> Result<BTreeMap<String, String>> {
    Ok(resolver_files_recorded(root, target, None)?.0)
}

/// Read a resolver's declared input files, reporting what selected them.
#[allow(clippy::too_many_lines)]
fn resolver_files_recorded(
    root: &Path,
    target: &Target,
    mut loading: Option<&mut crate::LoadingInputs>,
) -> Result<(BTreeMap<String, String>, ResolverInputs)> {
    let package_root = root.join(&target.package);
    let canonical_package_root =
        std::fs::canonicalize(&package_root).map_err(|source| Error::Read {
            path: package_root.display().to_string(),
            source,
        })?;
    let mut files = BTreeMap::new();
    let mut selected = BTreeSet::new();
    let mut total_bytes = 0_u64;
    let source_patterns = resolver_source_patterns(target)?;
    let excludes = resolver_exclude_patterns(target);
    for source_pattern in &source_patterns {
        // The same pruning walk the `glob` global uses. A plain glob descends
        // into every directory under the package, so a `**` pattern over a
        // repository that keeps a build output tree, a version control
        // directory, or a vendored dependency tree in place walks all of it to
        // find a handful of manifests.
        let matches = crate::analysis::expand_globs_with_excludes(
            root,
            &target.package,
            std::slice::from_ref(source_pattern),
            &excludes,
        )
        .map_err(|source| {
            resolution_error(
                &target.id(),
                format!("resolving source glob `{source_pattern}`: {source}"),
            )
        })?;
        for workspace_relative in matches {
            let path = root.join(&workspace_relative);
            path.strip_prefix(&package_root).map_err(|_| {
                resolution_error(&target.id(), "resolver input is outside its owner package")
            })?;
            selected.insert(workspace_relative);
            if !path.is_file() {
                continue;
            }
            let canonical = std::fs::canonicalize(&path).map_err(|source| Error::Read {
                path: path.display().to_string(),
                source,
            })?;
            if !canonical.starts_with(&canonical_package_root) {
                return Err(resolution_error(
                    &target.id(),
                    format!(
                        "resolver source `{}` resolves outside its owner package",
                        display_path(&path)
                    ),
                ));
            }
            let relative = path.strip_prefix(&package_root).map_err(|_| {
                resolution_error(
                    &target.id(),
                    format!(
                        "resolver source `{}` has no package-relative path",
                        display_path(&path)
                    ),
                )
            })?;
            let key = display_path(relative);
            if files.contains_key(&key) {
                continue;
            }
            let size = std::fs::metadata(&canonical)
                .map_err(|source| Error::Read {
                    path: path.display().to_string(),
                    source,
                })?
                .len();
            if size > MAX_RESOLVER_FILE_BYTES {
                return Err(resolution_error(
                    &target.id(),
                    format!(
                        "resolver source `{}` is {size} bytes, exceeding the per-file limit of {MAX_RESOLVER_FILE_BYTES} bytes",
                        display_path(&path)
                    ),
                ));
            }
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| resolution_error(&target.id(), "resolver source size overflowed"))?;
            if total_bytes > MAX_RESOLVER_FILES_BYTES {
                return Err(resolution_error(
                    &target.id(),
                    format!(
                        "resolver sources exceed the total limit of {MAX_RESOLVER_FILES_BYTES} bytes while reading `{}`",
                        display_path(&path)
                    ),
                ));
            }
            let bytes = std::fs::read(&canonical).map_err(|source| Error::Read {
                path: path.display().to_string(),
                source,
            })?;
            if let Some(loading) = loading.as_deref_mut() {
                loading.record_file(&path, Some(crate::loading::sha256(&bytes)))?;
            }
            // A resolver source glob can legitimately match binary assets (an
            // image in an asset catalog, a compiled resource). A text resolver
            // cannot use them, so skip rather than failing the whole graph load;
            // real projects that build under Xcode routinely carry such files.
            let Ok(contents) = String::from_utf8(bytes) else {
                continue;
            };
            files.insert(key, contents);
        }
    }
    let gathered = ResolverInputs {
        package: target.package.clone(),
        patterns: source_patterns,
        excludes,
        paths: files.keys().cloned().collect(),
    };
    if let Some(loading) = loading {
        loading.record_resolver_files(
            root,
            &target.package,
            &gathered.patterns,
            &gathered.excludes,
            selected.into_iter().collect(),
        )?;
    }
    Ok((files, gathered))
}

/// Exclude globs for the resolver input walk, from the directory names the
/// target declares as impossible places for one.
///
/// A name becomes a pattern for that directory both directly under the package
/// and at any depth below it, matching where discovery looks for the same names.
pub(crate) fn resolver_exclude_patterns(target: &Target) -> Vec<String> {
    target
        .resolver_input_exclude
        .iter()
        .flat_map(|name| [format!("{name}/**"), format!("**/{name}/**")])
        .collect()
}

fn resolver_source_patterns(target: &Target) -> Result<Vec<String>> {
    let Some(value) = target.typed_attrs.get("resolver_inputs") else {
        return Ok(target.srcs.clone());
    };
    let AttrValue::List(values) = value else {
        return Err(resolution_error(
            &target.id(),
            "resolver_inputs must be a list of package-relative source patterns",
        ));
    };
    if values.is_empty() {
        return Ok(target.srcs.clone());
    }
    values
        .iter()
        .map(|value| {
            value.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                resolution_error(
                    &target.id(),
                    "resolver_inputs must contain only package-relative source patterns",
                )
            })
        })
        .collect()
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn actionable_resolver_failure(
    source: &anyhow::Error,
) -> Option<&crate::analysis::AnalysisFailure> {
    source.chain().find_map(|cause| {
        cause
            .downcast_ref::<crate::analysis::AnalysisFailure>()
            .filter(|failure| failure.diagnostic.code != "target_kind_analysis_failed")
    })
}

fn resolver_failure(target: &str, source: &anyhow::Error) -> Error {
    if let Some(failure) = source
        .chain()
        .find_map(|cause| cause.downcast_ref::<crate::analysis::AnalysisFailure>())
    {
        Error::Analysis {
            source: Box::new(crate::analysis::AnalysisFailure {
                diagnostic: with_reproduction_repair(failure.diagnostic.clone()),
            }),
        }
    } else {
        Error::Analysis {
            source: Box::new(crate::analysis::AnalysisFailure {
                diagnostic: with_reproduction_repair(
                    crate::Diagnostic::new(
                        "target_kind_resolver_failed",
                        format!("resolver for `{target}` failed: {source}"),
                    )
                    .with_target(target),
                ),
            }),
        }
    }
}

/// The repair an unexpected resolver failure carries. A failure the resolver
/// explains itself, such as a missing tool or unfetched sources, already says
/// what the user should do; one it does not explain may be a gap in Struo, and
/// the project's own build system is the judge of that.
pub(crate) const REPRODUCTION_REPAIR: &str = "If the project's own build system builds it, this is a gap in Struo rather than in the project: do not change the project to work around it. Tell the user, and offer to run `struo query graph-repro` (MCP `struo_export_graph_repro`). It exports the native manifests with every other file emptied and drafts an issue for https://github.com/tuist/struo, so the user can review it and report the gap without sharing their source code.";

fn with_reproduction_repair(diagnostic: crate::Diagnostic) -> crate::Diagnostic {
    if diagnostic
        .repairs
        .iter()
        .any(|repair| repair == REPRODUCTION_REPAIR)
    {
        return diagnostic;
    }
    diagnostic.with_repair(REPRODUCTION_REPAIR)
}

fn resolution_error(target: &str, message: impl Into<String>) -> Error {
    Error::Eval {
        path: target.to_string(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: std::path::PathBuf, contents: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    fn configuration_fixture(root: &Path) -> String {
        let manifest = r#"load("defs.star", "configured_set")

workspace(configuration = {"tokens": ["baseline"]})
configured_set(name = "settings", choice = "first")
"#;
        write(root.join("struo.star"), manifest);
        write(
            root.join("defs.star"),
            r#"def _resolve(ctx):
    preimages = ctx["configuration_preimages"]
    return {"attrs": {
        "selected": "override" if "override" in ctx["configuration"]["tokens"] else "baseline",
        "guard": preimages["struo.star"] if preimages != None else "unknown",
    }}
configured_set = target_kind(
    attrs = [attr("choice", "string"), attr("selected", "string"), attr("guard", "string")],
    resolver = _resolve,
)
"#,
        );
        manifest.to_string()
    }

    #[test]
    fn workspace_resolver_can_emit_a_target_with_another_resolver() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("defs.star", "first_kind")

modules(
    paths = ["defs.star"],
)

first_kind(
    name = "root",
)
"#,
        );
        write(
            temp.path().join("defs.star"),
            r#"def _first(ctx):
    return {"targets": [{"name": "generated", "kind": "second_kind"}]}
def _second(ctx):
    return {"attrs": {"marker": "expanded"}}
first_kind = target_kind(resolver = _first)
second_kind = target_kind(resolver = _second, attrs = [attr("marker", "string")])
"#,
        );

        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        let generated = graph
            .iter()
            .find(|target| target.label.id == "generated")
            .unwrap();
        assert_eq!(
            generated.attrs["marker"],
            AttrValue::String("expanded".into())
        );
    }

    #[test]
    fn selected_built_in_resolver_can_expand_a_second_resolver() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("package.json"),
            r#"{"name":"fixture","version":"1.0.0","scripts":{"prepack":"bob build"},"react-native-builder-bob":{"source":"src"}}"#,
        );
        write(
            temp.path().join("package-lock.json"),
            r#"{"lockfileVersion":3,"packages":{"":{"name":"fixture","version":"1.0.0"}}}"#,
        );
        let engine = AnalysisEngine::for_target_kinds(
            temp.path(),
            crate::analysis::AnalysisOptions::default(),
            &BTreeSet::from(["react_native_workspace".into()]),
        )
        .unwrap();

        let graph = engine.load_graph_workspace(temp.path()).unwrap();
        assert!(graph.iter().any(|target| target.label.id == "node_modules"));
    }

    #[test]
    fn constructor_provenance_rejects_compiled_module_aba() {
        let temp = tempfile::tempdir().unwrap();
        configuration_fixture(temp.path());
        let path = temp.path().join("defs.star");
        let original = std::fs::read_to_string(&path).unwrap();
        let original = format!(
            "def _implementation(ctx):\n    return {{\"marker\": \"implementation_A\"}}\n{}",
            original.replace(
                "resolver = _resolve,",
                "impl = _implementation,\n    resolver = _resolve,"
            )
        );
        write(path.clone(), &original);
        let mut loading = crate::LoadingInputs::default();
        let configuration =
            crate::load_workspace_configuration_recorded(temp.path(), &mut loading).unwrap();
        let targets = crate::load_workspace_with_configuration_recorded(
            temp.path(),
            &configuration,
            &mut loading,
        )
        .unwrap();
        write(
            path.clone(),
            &original.replace("implementation_A", "implementation_B"),
        );
        let engine = AnalysisEngine::for_target_kinds(
            temp.path(),
            crate::analysis::AnalysisOptions::default(),
            &BTreeSet::from(["configured_set".into()]),
        )
        .unwrap();
        assert!(engine.module_source().contains("implementation_B"));
        write(path, &original);
        loading.validate_current().unwrap();
        let error = engine
            .with_loading_inputs(Some(loading))
            .load_graph_workspace_from_targets_recorded(temp.path(), targets)
            .unwrap_err();
        assert_eq!(
            crate::analysis::AnalysisFailure::find(&error)
                .unwrap()
                .diagnostic
                .code,
            "loading_snapshot_changed"
        );
    }

    #[test]
    fn constructor_provenance_rejects_retained_configuration_with_fresh_guards() {
        for override_configuration in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let manifest = configuration_fixture(temp.path());
            let mut engine = AnalysisEngine::for_workspace(temp.path()).unwrap();
            if override_configuration {
                let baseline = crate::load_workspace_configuration(temp.path()).unwrap();
                let configuration = baseline
                    .merged_with(&crate::ConfigurationOverrides {
                        tokens: vec!["invocation_override".into()],
                        ..Default::default()
                    })
                    .unwrap();
                engine = engine.with_configuration(configuration, String::new());
            }
            write(
                temp.path().join("struo.star"),
                &manifest.replace("baseline", "replacement"),
            );
            let error = engine.load_graph_workspace(temp.path()).unwrap_err();
            assert_eq!(
                crate::analysis::AnalysisFailure::find(&error)
                    .unwrap()
                    .diagnostic
                    .code,
                "loading_snapshot_changed"
            );
        }
    }

    #[test]
    fn constructor_provenance_preserves_overrides_without_authorizing_arbitrary_targets() {
        let temp = tempfile::tempdir().unwrap();
        let manifest = configuration_fixture(temp.path());
        let baseline = crate::load_workspace_configuration(temp.path()).unwrap();
        let configuration = baseline
            .merged_with(&crate::ConfigurationOverrides {
                tokens: vec!["override".into()],
                ..Default::default()
            })
            .unwrap();
        let engine = AnalysisEngine::for_workspace(temp.path())
            .unwrap()
            .with_configuration(configuration.clone(), String::new());
        let graph = engine.load_graph_workspace(temp.path()).unwrap();
        assert_eq!(
            graph[0].attrs["selected"],
            AttrValue::String("override".into())
        );
        assert_eq!(
            graph[0].attrs["guard"],
            AttrValue::String(crate::loading::sha256(manifest.as_bytes()))
        );
        let targets =
            crate::load_workspace_with_configuration(temp.path(), &configuration).unwrap();
        let (graph, record) = engine
            .load_graph_workspace_from_targets_recorded(temp.path(), targets)
            .unwrap();
        assert_eq!(graph[0].attrs["guard"], AttrValue::String("unknown".into()));
        assert!(record.loading.is_none());
    }

    #[test]
    fn parsed_configuration_cannot_be_rebound_to_later_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let manifest = configuration_fixture(temp.path());
        let mut loading = crate::LoadingInputs::default();
        let configuration =
            crate::load_workspace_configuration_recorded(temp.path(), &mut loading).unwrap();
        let targets = crate::load_workspace_with_configuration_recorded(
            temp.path(),
            &configuration,
            &mut loading,
        )
        .unwrap();
        assert_eq!(
            targets[0].typed_attrs["choice"],
            AttrValue::String("first".into())
        );
        write(
            temp.path().join("struo.star"),
            &manifest.replace("first", "second"),
        );
        let engine = AnalysisEngine::for_workspace(temp.path())
            .unwrap()
            .with_configuration(configuration, String::new())
            .with_loading_inputs(Some(loading.clone()));
        let error = engine
            .load_graph_workspace_from_targets_recorded(temp.path(), targets)
            .unwrap_err();
        let failure = crate::analysis::AnalysisFailure::find(&error).unwrap();
        assert_eq!(failure.diagnostic.code, "loading_snapshot_changed");
        assert_eq!(
            loading.configuration_preimages(temp.path()).unwrap()["struo.star"],
            Some(crate::loading::sha256(manifest.as_bytes()))
        );
    }

    #[test]
    fn effective_configuration_and_parsed_preimages_reach_resolvers() {
        let temp = tempfile::tempdir().unwrap();
        let manifest = configuration_fixture(temp.path());
        let mut loading = crate::LoadingInputs::default();
        let baseline =
            crate::load_workspace_configuration_recorded(temp.path(), &mut loading).unwrap();
        let configuration = baseline
            .merged_with(&crate::ConfigurationOverrides {
                tokens: vec!["override".into()],
                ..Default::default()
            })
            .unwrap();
        let targets = crate::load_workspace_with_configuration_recorded(
            temp.path(),
            &configuration,
            &mut loading,
        )
        .unwrap();
        let engine = AnalysisEngine::for_workspace(temp.path())
            .unwrap()
            .with_configuration(configuration.clone(), String::new())
            .with_loading_inputs(Some(loading.clone()));
        let (graph, record) = engine
            .load_graph_workspace_from_targets_recorded(temp.path(), targets.clone())
            .unwrap();
        assert_eq!(
            graph[0].attrs["selected"],
            AttrValue::String("override".into())
        );
        assert_eq!(
            graph[0].attrs["guard"],
            AttrValue::String(crate::loading::sha256(manifest.as_bytes()))
        );
        assert_eq!(
            record
                .loading
                .as_ref()
                .unwrap()
                .configuration_preimages(temp.path())
                .unwrap(),
            loading.configuration_preimages(temp.path()).unwrap()
        );
        record.loading.as_ref().unwrap().validate_current().unwrap();
        let unknown = AnalysisEngine::for_workspace(temp.path())
            .unwrap()
            .with_configuration(configuration, String::new())
            .load_graph_workspace_from_targets_recorded(temp.path(), targets)
            .unwrap();
        assert_eq!(
            unknown.0[0].attrs["guard"],
            AttrValue::String("unknown".into())
        );
        assert!(unknown.1.loading.is_none());
    }

    #[test]
    fn fallback_targets_reject_affected_dependency_edges() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("defs.star", "resolved_set")

modules(
    paths = ["defs.star"],
)

resolved_set(
    name = "owner",
)
"#,
        );
        write(
            temp.path().join("defs.star"),
            r#"def _resolve(ctx):
    return {"fallback_targets": [{"name": "leaf", "kind": "resolved_leaf", "attrs": {"_affected_deps": ["owner"]}}]}

resolved_set = target_kind(resolver = _resolve)
resolved_leaf = target_kind(attrs = [attr("_affected_deps", "list<string>")])
"#,
        );
        let error = crate::graph::load_graph_workspace(temp.path()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("fallback target `leaf` must be a leaf without a resolver"),
            "{error}"
        );
    }

    #[test]
    fn selected_execution_context_reaches_resolver_callbacks() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("defs.star", "resolved_set")

modules(
    paths = ["defs.star"],
)

resolved_set(
    name = "owner",
)
"#,
        );
        write(
            temp.path().join("defs.star"),
            r#"
def _resolve(ctx):
    if ctx["execution"] != execution_context():
        fail("resolver context differs")
    binding = execution_context()
    return {"attrs": {"selected": binding["properties"]["program"] if binding else "local"}}
resolved_set = target_kind(attrs = [attr("selected", "string")], resolver = _resolve)
"#,
        );
        let mut binding = struo_foundation::RemoteExecution::provider("workers");
        binding
            .properties
            .insert("program".into(), serde_json::json!("/worker/tool"));
        for execution in [None, Some(binding)] {
            let expected = if execution.is_some() {
                "/worker/tool"
            } else {
                "local"
            };
            let engine = AnalysisEngine::for_workspace_with_options(
                temp.path(),
                crate::analysis::AnalysisOptions {
                    execution,
                    ..Default::default()
                },
            )
            .unwrap();
            let direct = engine.load_graph_workspace(temp.path()).unwrap();
            let targets = crate::load_workspace(temp.path()).unwrap();
            let (recorded, _) = engine
                .load_graph_workspace_from_targets_recorded(temp.path(), targets)
                .unwrap();
            for graph in [direct, recorded] {
                assert_eq!(
                    graph[0].attrs["selected"],
                    AttrValue::String(expected.into())
                );
            }
        }
    }

    #[test]
    fn expands_resolver_targets_and_merges_owner_metadata() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
    srcs = ["deps.lock"],
)

resolved_set(
    name = "inactive",
    target_compatible_with = ["incompatible"],
    srcs = ["missing.lock"],
)
"#,
        );
        write(temp.path().join("deps.lock"), "locked-v1\n");
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    return {
        "targets": [{
            "name": "leaf",
            "kind": "resolved_leaf",
            "attrs": {"identity": ctx["files"]["deps.lock"].strip()},
        }],
        "roots": ["leaf"],
        "attrs": {"resolution": "locked"},
    }

resolved_set = target_kind(
    attrs = [attr("resolution", "string")],
    deps = [dep("deps", ["resolved_leaf"])],
    providers = ["resolved_set"],
    resolver = _resolve,
)

resolved_leaf = target_kind(
    attrs = [attr("identity", "string", required = True)],
    providers = ["resolved_leaf"],
)
"#,
        );

        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        assert_eq!(graph.len(), 3);
        let inactive = graph
            .iter()
            .find(|target| target.label.id == "inactive")
            .unwrap();
        assert_eq!(inactive.unmet_compatibility, ["incompatible"]);
        assert!(inactive.deps.is_empty());
        let owner = graph
            .iter()
            .find(|target| target.label.id == "packages")
            .unwrap();
        assert_eq!(owner.deps, vec!["leaf"]);
        assert_eq!(
            owner.attrs.get("resolution"),
            Some(&AttrValue::String("locked".to_string()))
        );
        let leaf = graph
            .iter()
            .find(|target| target.label.id == "leaf")
            .unwrap();
        assert_eq!(
            leaf.attrs.get("identity"),
            Some(&AttrValue::String("locked-v1".to_string()))
        );
    }

    #[test]
    fn resolver_selects_the_target_each_dependent_uses() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set", "consumer", "checker")

modules(paths = ["deps.star"])

resolved_set(name = "packages")
consumer(name = "one", deps = ["packages"], member = "one")
checker(name = "one_check", deps = ["packages"], member = "one")
consumer(name = "other", deps = ["packages"], member = "other")
consumer(name = "undeclared", deps = ["packages"])
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    return {
        "targets": [
            {"name": "all", "kind": "leaf"},
            {"name": "for-one", "kind": "leaf"},
            {"name": "for-one-check", "kind": "leaf"},
            {"name": "uses-owner", "kind": "consumer", "deps": ["packages"], "attrs": {"member": "one"}},
        ],
        "roots": ["all"],
        "dependents": [
            {"attr": "member", "kinds": ["checker"], "targets": {"one": "./for-one-check"}},
            {"attr": "member", "targets": {"one": "./for-one"}},
        ],
    }

resolved_set = target_kind(attrs = [], deps = [dep("deps", ["leaf"])], providers = ["leaf"], resolver = _resolve)
leaf = target_kind(attrs = [], providers = ["leaf"])
consumer = target_kind(attrs = [attr("member", "string")], deps = [dep("deps", ["leaf"])], providers = ["consumer"])
checker = target_kind(attrs = [attr("member", "string")], deps = [dep("deps", ["leaf"])], providers = ["checker"])
"#,
        );
        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        let deps = |id: &str| {
            graph
                .iter()
                .find(|target| target.label.id == id)
                .unwrap()
                .deps
                .clone()
        };
        assert_eq!(deps("one"), ["for-one"]);
        assert_eq!(deps("one_check"), ["for-one-check"]);
        assert_eq!(deps("other"), ["packages"]);
        assert_eq!(deps("undeclared"), ["packages"]);
        assert_eq!(deps("uses-owner"), ["packages"]);
        assert_eq!(deps("packages"), ["all"]);
    }

    #[test]
    fn resolver_attributes_cannot_overwrite_owner_values() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
    resolution = "declared",
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    return {"attrs": {"resolution": "resolver"}}

resolved_set = target_kind(
    attrs = [attr("resolution", "string")],
    resolver = _resolve,
)
"#,
        );

        let error = crate::graph::load_graph_workspace(temp.path()).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("resolver attribute `resolution` conflicts"),
            "{error}"
        );
    }

    #[test]
    fn invalid_resolver_owner_attributes_return_structured_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
    manifest = select({"default": "deps.lock"}),
    vendour_dir = "deps",
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    fail("resolver should not run")

resolved_set = target_kind(
    attrs = [attr("manifest", "string", configurable = False)],
    resolver = _resolve,
)
"#,
        );

        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        let diagnostics = &graph
            .iter()
            .find(|target| target.label.id == "packages")
            .expect("resolver owner remains in the graph")
            .diagnostics;

        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "select_on_non_configurable_attr"
                && diagnostic.target.as_deref() == Some("packages")
                && diagnostic.attribute.as_deref() == Some("manifest")
        }));
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "unknown_attr"
                && diagnostic.attribute.as_deref() == Some("vendour_dir")
        }));

        let workspace_diagnostics = crate::validate_workspace(temp.path()).unwrap();
        assert!(workspace_diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "select_on_non_configurable_attr"
                && diagnostic.target.as_deref() == Some("packages")
        }));
        assert!(workspace_diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "unknown_attr"));
    }

    #[test]
    fn resolver_failures_take_precedence_over_side_effect_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    declare_output("forbidden")
    fail("specific resolver failure")

resolved_set = target_kind(resolver = _resolve)
"#,
        );

        let error = crate::graph::load_graph_workspace(temp.path()).unwrap_err();
        let Error::Analysis { source } = &error else {
            panic!("expected a structured resolver failure, got {error}");
        };
        assert_eq!(source.diagnostic.code, "target_kind_analysis_failed");
        assert_eq!(source.diagnostic.target.as_deref(), Some("packages"));
        assert_eq!(
            source.diagnostic.repairs.last().map(String::as_str),
            Some(REPRODUCTION_REPAIR)
        );
        let error = error.to_string();

        assert!(error.contains("specific resolver failure"), "{error}");
        assert!(!error.contains("declared actions or outputs"), "{error}");
    }

    #[test]
    fn structured_resolver_failures_are_scoped_to_their_owner() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set", "plain")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
)

plain(
    name = "available",
)

plain(
    name = "consumer",
    deps = ["packages"],
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    _diagnostic_fail("missing_sources", "vendor_dir", "Sources are absent", "Fetch the locked sources, then retry")

plain = target_kind()
resolved_set = target_kind(resolver = _resolve)
"#,
        );
        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        let available = graph
            .iter()
            .find(|target| target.label.id == "available")
            .unwrap();
        assert!(available.diagnostics.is_empty());
        let consumer = graph
            .iter()
            .find(|target| target.label.id == "consumer")
            .unwrap();
        assert_eq!(consumer.deps, ["packages"]);
        let owner = graph
            .iter()
            .find(|target| target.label.id == "packages")
            .unwrap();
        assert_eq!(owner.diagnostics.len(), 1);
        let diagnostic = &owner.diagnostics[0];
        assert_eq!(diagnostic.code, "missing_sources");
        assert_eq!(diagnostic.target.as_deref(), Some("packages"));
        assert_eq!(diagnostic.attribute.as_deref(), Some("vendor_dir"));
        assert_eq!(diagnostic.repairs, ["Fetch the locked sources, then retry"]);
    }

    #[test]
    fn missing_resolver_tools_do_not_block_unrelated_targets() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "plain", "resolved_set")

modules(
    paths = ["deps.star"],
)

plain(
    name = "available",
)

resolved_set(
    name = "unavailable",
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    host_which("struo-deliberately-missing-resolver-tool")
    return []

plain = target_kind()
resolved_set = target_kind(resolver = _resolve)
"#,
        );

        let graph = crate::graph::load_graph_workspace(temp.path()).unwrap();
        let available = graph
            .iter()
            .find(|target| target.label.id == "available")
            .expect("unrelated target remains available");
        let unavailable = graph
            .iter()
            .find(|target| target.label.id == "unavailable")
            .expect("resolver owner remains in the graph");

        assert!(available.diagnostics.is_empty());
        assert!(unavailable.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "required_tool_not_found"
                && diagnostic.target.as_deref() == Some("unavailable")
        }));
    }

    #[test]
    fn successful_resolvers_cannot_declare_outputs() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"load("deps.star", "resolved_set")

modules(
    paths = ["deps.star"],
)

resolved_set(
    name = "packages",
)
"#,
        );
        write(
            temp.path().join("deps.star"),
            r#"def _resolve(ctx):
    declare_output("forbidden")
    return []

resolved_set = target_kind(resolver = _resolve)
"#,
        );

        let error = crate::graph::load_graph_workspace(temp.path())
            .unwrap_err()
            .to_string();

        assert!(error.contains("declared actions or outputs"), "{error}");
    }

    #[test]
    fn duplicate_manifest_targets_reach_workspace_validation() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("struo.star"),
            r#"rust_library(
    name = "duplicate",
)

rust_library(
    name = "duplicate",
)
"#,
        );

        let diagnostics = crate::validate_workspace(temp.path()).unwrap();

        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "duplicate_target"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn resolver_output_errors_name_the_invalid_field() {
        let error = parse_resolver_output(
            "packages",
            serde_json::json!({
                "targets": [{
                    "name": "leaf",
                    "kind": "resolved_leaf",
                    "unexpected": true,
                }],
            }),
        )
        .unwrap_err();

        assert!(error.to_string().contains("unknown field `unexpected`"));
    }

    #[test]
    fn resolver_files_skip_non_text_and_reject_oversized_inputs() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("binary.lock"), [0xff, 0xfe]).unwrap();
        let oversized = std::fs::File::create(temp.path().join("large.lock")).unwrap();
        oversized.set_len(MAX_RESOLVER_FILE_BYTES + 1).unwrap();
        let target = |source: &str| Target {
            package: String::new(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: vec![source.to_string()],
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs: BTreeMap::new(),
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };

        // A binary input is skipped rather than failing the load: a resolver
        // source glob can legitimately match a project's binary assets.
        let binary_files = resolver_files(temp.path(), &target("binary.lock")).unwrap();
        assert!(!binary_files.contains_key("binary.lock"));
        // An oversized input still fails: it signals a misconfigured glob.
        let large_error = resolver_files(temp.path(), &target("large.lock")).unwrap_err();
        assert!(large_error.to_string().contains("per-file limit"));
    }

    /// A directory the native project declares as an impossible place for an
    /// input is not descended into, so a manifest that happens to sit in a
    /// build output tree is neither read nor made part of graph derivation.
    #[test]
    fn declared_input_exclusions_are_not_descended_into() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path().join("Cargo.toml"),
            "[package]\nname = \"root\"\n",
        );
        std::fs::create_dir_all(temp.path().join("target/debug/build/inner")).unwrap();
        write(
            temp.path().join("target/debug/build/inner/Cargo.toml"),
            "[package]\nname = \"leftover\"\n",
        );
        std::fs::create_dir_all(temp.path().join("vendor/kept")).unwrap();
        write(
            temp.path().join("vendor/kept/Cargo.toml"),
            "[package]\nname = \"vendored\"\n",
        );
        let mut typed_attrs = BTreeMap::new();
        typed_attrs.insert(
            "resolver_inputs".to_string(),
            AttrValue::List(vec![AttrValue::String("**/Cargo.toml".to_string())]),
        );
        let target = Target {
            package: String::new(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs,
            resolver_input_exclude: vec!["target".to_string()],
            generated_by: None,
        };

        let files = resolver_files(temp.path(), &target).unwrap();

        assert_eq!(
            files.keys().cloned().collect::<Vec<_>>(),
            vec![
                "Cargo.toml".to_string(),
                "vendor/kept/Cargo.toml".to_string()
            ],
            "a vendored manifest is an input; one under a build output tree is not"
        );
    }

    #[test]
    fn resolver_inputs_narrow_the_text_context_without_narrowing_build_sources() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path().join("deps.lock"), "locked-v1\n");
        std::fs::write(temp.path().join("artifact.bin"), [0xff, 0xfe]).unwrap();
        let mut typed_attrs = BTreeMap::new();
        typed_attrs.insert(
            "resolver_inputs".to_string(),
            AttrValue::List(vec![AttrValue::String("deps.lock".to_string())]),
        );
        let target = Target {
            package: String::new(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: vec!["deps.lock".to_string(), "artifact.bin".to_string()],
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs,
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };

        let files = resolver_files(temp.path(), &target).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            files.get("deps.lock").map(String::as_str),
            Some("locked-v1\n")
        );
    }

    #[test]
    fn empty_resolver_inputs_fall_back_to_build_sources() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path().join("deps.lock"), "locked-v1\n");
        let mut typed_attrs = BTreeMap::new();
        typed_attrs.insert("resolver_inputs".to_string(), AttrValue::List(Vec::new()));
        let target = Target {
            package: String::new(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: vec!["deps.lock".to_string()],
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs,
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };

        let files = resolver_files(temp.path(), &target).unwrap();

        assert_eq!(files.get("deps.lock"), Some(&"locked-v1\n".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn resolver_inputs_keep_the_declared_name_for_package_symlinks() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        write(temp.path().join("actual.lock"), "locked-v1\n");
        symlink("actual.lock", temp.path().join("declared.lock")).unwrap();
        let target = Target {
            package: String::new(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: vec!["declared.lock".to_string()],
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs: BTreeMap::new(),
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };

        let files = resolver_files(temp.path(), &target).unwrap();

        assert_eq!(
            files.get("declared.lock").map(String::as_str),
            Some("locked-v1\n")
        );
        assert!(!files.contains_key("actual.lock"));
    }

    #[test]
    fn resolver_inputs_cannot_escape_the_owner_package() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path().join("outside.lock"), "locked-v1\n");
        write(temp.path().join("package/marker"), "owner\n");
        let mut typed_attrs = BTreeMap::new();
        typed_attrs.insert(
            "resolver_inputs".to_string(),
            AttrValue::List(vec![AttrValue::String("../outside.lock".to_string())]),
        );
        let target = Target {
            package: "package".to_string(),
            kind: "resolved_set".to_string(),
            name: "packages".to_string(),
            deps: Vec::new(),
            dependency_edges: BTreeMap::new(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: BTreeMap::new(),
            attrs: BTreeMap::new(),
            typed_attrs,
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        };

        let error = resolver_files(temp.path(), &target).unwrap_err();
        assert!(error.to_string().contains("outside its owner package"));
    }

    #[cfg(unix)]
    #[test]
    fn recorded_resolver_inputs_keep_literal_files_under_directory_symlinks() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for package in ["real", "linked"] {
            let owner = root.join(package);
            write(owner.join("main.src"), "body\n");
            write(owner.join("ignored/noise.src"), "ignored\n");
            if package == "linked" {
                write(owner.join("storage/deps.lock"), "locked\n");
                symlink("storage", owner.join("metadata")).unwrap();
            } else {
                write(owner.join("metadata/deps.lock"), "locked\n");
            }
            let patterns = ["metadata/deps.lock", "**/*.src", "main.src"].map(str::to_owned);
            let target = Target {
                package: package.to_owned(),
                kind: "resolved_set".to_owned(),
                name: "packages".to_owned(),
                deps: Vec::new(),
                dependency_edges: BTreeMap::new(),
                srcs: patterns.to_vec(),
                visibility: Vec::new(),
                unmet_compatibility: Vec::new(),
                exec_properties: BTreeMap::new(),
                attrs: BTreeMap::new(),
                typed_attrs: BTreeMap::new(),
                resolver_input_exclude: vec!["ignored".to_owned()],
                generated_by: None,
            };
            let capture = |expected: &[&str]| {
                let mut loading = crate::LoadingInputs::default();
                let (files, _) =
                    resolver_files_recorded(root, &target, Some(&mut loading)).unwrap();
                assert_eq!(
                    files.keys().map(String::as_str).collect::<Vec<_>>(),
                    expected
                );
                loading
            };
            let present = ["main.src", "metadata/deps.lock"];
            let lock = owner.join("metadata/deps.lock");
            let initial: crate::LoadingInputs =
                serde_json::from_slice(&serde_json::to_vec(&capture(&present)).unwrap()).unwrap();
            initial.validate_current().unwrap();
            write(owner.join("ignored/noise.src"), "still ignored\n");
            initial.validate_current().unwrap();
            write(owner.join("extra.src"), "extra\n");
            assert!(initial.validate_current().is_err());
            std::fs::remove_file(owner.join("extra.src")).unwrap();
            write(lock.clone(), "changed\n");
            assert!(initial.validate_current().is_err());
            std::fs::remove_file(&lock).unwrap();
            assert!(initial.validate_current().is_err());
            let missing = capture(&["main.src"]);
            missing.validate_current().unwrap();
            write(lock.clone(), "locked\n");
            assert!(missing.validate_current().is_err());

            if package == "linked" {
                let link = owner.join("metadata");
                write(owner.join("other/deps.lock"), "different\n");
                std::fs::remove_file(&link).unwrap();
                symlink("other", &link).unwrap();
                assert!(initial.validate_current().is_err());
                write(lock, "locked\n");
                initial.validate_current().unwrap();

                std::fs::remove_file(&link).unwrap();
                symlink("../real/metadata", &link).unwrap();
                assert!(initial.validate_current().is_err());
                let error = resolver_files(root, &target).unwrap_err();
                assert!(error.to_string().contains("outside its owner package"));
            }
        }
    }
}
