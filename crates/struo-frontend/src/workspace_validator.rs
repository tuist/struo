use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::BuildHasher;
use std::path::Path;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use crate::{
    load_graph_workspace, target_kind_schemas_for_workspace, AttrValue, Diagnostic, GraphTarget,
    TargetKindSchema,
};

/// Read-only target lookup table accepted by graph validators so callers that
/// already store targets in a hash map do not need to rebuild a `BTreeMap` on
/// every deferred expansion.
pub trait TargetIndex {
    fn get_target(&self, id: &str) -> Option<&GraphTarget>;
    fn contains_target(&self, id: &str) -> bool {
        self.get_target(id).is_some()
    }
    fn target_len(&self) -> usize;
    fn target_ids(&self) -> Vec<&str>;
}

impl TargetIndex for BTreeMap<&str, &GraphTarget> {
    fn get_target(&self, id: &str) -> Option<&GraphTarget> {
        self.get(id).copied()
    }

    fn target_len(&self) -> usize {
        self.len()
    }

    fn target_ids(&self) -> Vec<&str> {
        self.keys().copied().collect()
    }
}

impl<S: BuildHasher> TargetIndex for HashMap<String, Arc<GraphTarget>, S> {
    fn get_target(&self, id: &str) -> Option<&GraphTarget> {
        self.get(id).map(Arc::as_ref)
    }

    fn target_len(&self) -> usize {
        self.len()
    }

    fn target_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }
}

mod sources;
use sources::validate_sources;
pub use sources::{edit_distance, nearest_name};

pub fn validate_workspace(workspace: &Path) -> crate::Result<Vec<Diagnostic>> {
    let graph = load_graph_workspace(workspace)?;
    validate_workspace_graph(workspace, &graph)
}

pub fn validate_workspace_graph(
    workspace: &Path,
    graph: &[GraphTarget],
) -> crate::Result<Vec<Diagnostic>> {
    let schemas = target_kind_schemas_for_workspace(workspace)?;
    Ok(validate_graph(workspace, graph, &schemas))
}

pub(crate) fn validate_graph(
    workspace: &Path,
    graph: &[GraphTarget],
    schemas: &[TargetKindSchema],
) -> Vec<Diagnostic> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let checked = graph.iter().collect::<Vec<_>>();
    validate_targets(workspace, &targets, &checked, schemas)
}

/// [`validate_graph`] for a graph whose producers have not all run in this
/// workspace. A source pattern `awaited` accepts names files a producer of
/// the graph writes, so matching none yet is not a diagnostic. When
/// `changed_paths` is provided, the caller knows the filesystem outside
/// `changed_paths` has not moved since the graph was previously validated.
pub(crate) fn validate_graph_awaiting_changes(
    workspace: &Path,
    graph: &[GraphTarget],
    schemas: &[TargetKindSchema],
    awaited: &dyn Fn(&str) -> bool,
    changed_paths: Option<&BTreeSet<String>>,
) -> Vec<Diagnostic> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let checked = graph.iter().collect::<Vec<_>>();
    validate_targets_awaiting(
        workspace,
        &targets,
        &checked,
        &[],
        schemas,
        awaited,
        &|_| false,
        changed_paths,
    )
}

/// [`validate_graph_awaiting_changes`] over borrowed target references, for
/// callers that already hold them without cloning the graph.
pub(crate) fn validate_graph_refs_awaiting(
    workspace: &Path,
    graph: &[&GraphTarget],
    schemas: &[TargetKindSchema],
    awaited: &dyn Fn(&str) -> bool,
) -> Vec<Diagnostic> {
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), *target))
        .collect::<BTreeMap<_, _>>();
    validate_targets_awaiting(
        workspace,
        &targets,
        graph,
        &[],
        schemas,
        awaited,
        &|_| false,
        None,
    )
}

/// Check only source patterns affected by `changed_paths`, for a graph whose
/// exact targets and untouched sources already passed [`validate_graph_awaiting_changes`]
/// under the same schemas.
pub(crate) fn validate_graph_sources_awaiting_changes(
    workspace: &Path,
    graph: &[GraphTarget],
    awaited: &dyn Fn(&str) -> bool,
    changed_paths: &BTreeSet<String>,
) -> Vec<Diagnostic> {
    let checked = graph.iter().collect::<Vec<_>>();
    let targets = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<BTreeMap<_, _>>();
    let mut diagnostics = Vec::new();
    validate_sources(
        workspace,
        &targets,
        &checked,
        awaited,
        Some(changed_paths),
        &mut diagnostics,
    );
    diagnostics.sort_by(|left, right| {
        (&left.target, &left.attribute, &left.code, &left.message).cmp(&(
            &right.target,
            &right.attribute,
            &right.code,
            &right.message,
        ))
    });
    diagnostics.dedup();
    diagnostics
}

/// The diagnostics of the `checked` targets, resolving every reference they
/// make against `targets`. Cycles are reported when one passes through a
/// checked target.
pub(crate) fn validate_targets(
    workspace: &Path,
    targets: &BTreeMap<&str, &GraphTarget>,
    checked: &[&GraphTarget],
    schemas: &[TargetKindSchema],
) -> Vec<Diagnostic> {
    validate_targets_awaiting(
        workspace,
        targets,
        checked,
        &[],
        schemas,
        &|_| false,
        &|_| false,
        None,
    )
}

/// The diagnostics after a deferred expansion, where `direct` holds the newly
/// added, replaced, or newly reachable targets (or every target before the
/// first validation) and `dependents` holds already-validated targets whose
/// own declaration did not change but that depend on a target in `direct`.
/// `known_acyclic` identifies targets whose transitive dependency closure is
/// already validated and immutable, so cycle traversal can stop at them.
pub(crate) fn validate_expansion_targets(
    workspace: &Path,
    targets: &impl TargetIndex,
    direct: &[&GraphTarget],
    dependents: &[&GraphTarget],
    schemas: &[TargetKindSchema],
    known_acyclic: &dyn Fn(&str) -> bool,
) -> Vec<Diagnostic> {
    validate_targets_awaiting(
        workspace,
        targets,
        direct,
        dependents,
        schemas,
        &|_| false,
        known_acyclic,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn validate_targets_awaiting(
    workspace: &Path,
    targets: &impl TargetIndex,
    direct: &[&GraphTarget],
    dependents: &[&GraphTarget],
    schemas: &[TargetKindSchema],
    awaited: &dyn Fn(&str) -> bool,
    known_acyclic: &dyn Fn(&str) -> bool,
    changed_paths: Option<&BTreeSet<String>>,
) -> Vec<Diagnostic> {
    let mut diagnostics = direct
        .iter()
        .flat_map(|target| target.diagnostics.clone())
        .collect::<Vec<_>>();

    let schema_index = schemas
        .iter()
        .map(|schema| (schema.kind.as_str(), schema))
        .collect::<HashMap<_, _>>();

    validate_unique_ids(direct, &mut diagnostics);
    validate_target_schemas(direct, &schema_index, schemas, &mut diagnostics);
    validate_target_attributes(direct, &schema_index, targets, &mut diagnostics);
    validate_dependencies(direct, &schema_index, targets, &mut diagnostics);
    validate_visibility(direct, &schema_index, targets, &mut diagnostics);
    if !dependents.is_empty() {
        validate_target_attributes(dependents, &schema_index, targets, &mut diagnostics);
        validate_dependencies(dependents, &schema_index, targets, &mut diagnostics);
        validate_visibility(dependents, &schema_index, targets, &mut diagnostics);
    }
    validate_sources(
        workspace,
        targets,
        direct,
        awaited,
        changed_paths,
        &mut diagnostics,
    );
    validate_cycles(direct, targets, known_acyclic, &mut diagnostics);
    diagnostics.sort_by(|left, right| {
        (&left.target, &left.attribute, &left.code, &left.message).cmp(&(
            &right.target,
            &right.attribute,
            &right.code,
            &right.message,
        ))
    });
    diagnostics.dedup();
    diagnostics
}

fn validate_target_attributes(
    graph: &[&GraphTarget],
    schemas: &HashMap<&str, &TargetKindSchema>,
    targets: &impl TargetIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for target in graph {
        let Some(schema) = schemas.get(target.kind.as_str()).copied() else {
            continue;
        };
        for attr in schema.attrs.iter().filter(|attr| attr.ty == "target") {
            let Some(value) = target.attrs.get(&attr.name) else {
                continue;
            };
            for raw in target_attribute_values(value) {
                if raw.is_empty() {
                    continue;
                }
                let normalized = match crate::normalize_manifest_target(&target.label.package, raw)
                {
                    Ok(normalized) => normalized,
                    Err(error) => {
                        diagnostics.push(
                            Diagnostic::new(
                                "invalid_target_attribute",
                                format!(
                                    "target `{}` attribute `{}` has invalid target reference `{raw}`: {error}",
                                    target.label.id, attr.name
                                ),
                            )
                            .with_target(&target.label.id)
                            .with_attribute(&attr.name)
                            .with_repair(format!(
                                "Set `target.attrs.{}` to a valid workspace target",
                                attr.name
                            )),
                        );
                        continue;
                    }
                };
                if !targets.contains_target(normalized.as_str()) {
                    diagnostics.push(
                        Diagnostic::new(
                            "missing_target_attribute",
                            format!(
                                "target `{}` attribute `{}` references missing target `{normalized}`",
                                target.label.id, attr.name
                            ),
                        )
                        .with_target(&target.label.id)
                        .with_attribute(&attr.name)
                        .with_repair(format!(
                            "Declare target `{normalized}` or update `target.attrs.{}`",
                            attr.name
                        )),
                    );
                }
            }
        }
    }
}

fn target_attribute_values(value: &AttrValue) -> Vec<&str> {
    match value {
        AttrValue::String(value) => vec![value],
        AttrValue::Map(outer) if outer.len() == 1 => outer
            .get("select")
            .and_then(|value| match value {
                AttrValue::Map(branches) => Some(
                    branches
                        .values()
                        .filter_map(AttrValue::as_str)
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn validate_target_schemas(
    graph: &[&GraphTarget],
    schema_index: &HashMap<&str, &TargetKindSchema>,
    schemas: &[TargetKindSchema],
    diagnostics: &mut Vec<Diagnostic>,
) {
    const TARGETS_PER_WORKER: usize = 32;
    let workers = if crate::analysis::analysis_active() {
        1
    } else {
        crate::analysis::analysis_resource_pool()
            .limits()
            .cpu_slots
            .min(graph.len() / TARGETS_PER_WORKER)
    };
    if workers <= 1 {
        validate_target_schema_slice(graph, schema_index, schemas, diagnostics);
        return;
    }
    let chunk_size = graph.len().div_ceil(workers);
    let mut batches = std::thread::scope(|scope| {
        let handles = graph
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut local = Vec::new();
                    validate_target_schema_slice(chunk, schema_index, schemas, &mut local);
                    local
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("target schema validation panicked"))
            .collect::<Vec<_>>()
    });
    for batch in batches.drain(..) {
        diagnostics.extend(batch);
    }
}

fn validate_target_schema_slice(
    graph: &[&GraphTarget],
    schema_index: &HashMap<&str, &TargetKindSchema>,
    schemas: &[TargetKindSchema],
    diagnostics: &mut Vec<Diagnostic>,
) {
    for target in graph {
        if target.deferred.is_some() {
            continue;
        }
        crate::target_validator::validate_graph_target(target, schema_index, schemas, diagnostics);
    }
}

fn validate_unique_ids(graph: &[&GraphTarget], diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = BTreeSet::new();
    for target in graph {
        if !seen.insert(target.label.id.as_str()) {
            diagnostics.push(
                Diagnostic::new(
                    "duplicate_target",
                    format!("target `{}` is declared more than once", target.label.id),
                )
                .with_target(&target.label.id)
                .with_attribute("name")
                .with_repair("Rename or remove one duplicate target declaration"),
            );
        }
    }
}

fn validate_dependencies(
    graph: &[&GraphTarget],
    schemas: &HashMap<&str, &TargetKindSchema>,
    targets: &impl TargetIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Expanded targets share immutable definition lists. Only missing or
    // restricted dependencies need a diagnostic check for each consumer.
    let mut definitions = HashMap::new();
    for target in graph {
        let checks = definitions
            .entry(Arc::as_ptr(&target.definition_deps))
            .or_insert_with(|| {
                target
                    .definition_ids()
                    .filter_map(|id| {
                        let dependency = targets.get_target(id);
                        if dependency.is_some_and(|dep| dep.visibility.is_empty()) {
                            return None;
                        }
                        Some((id, dependency))
                    })
                    .collect::<Vec<_>>()
            });
        for &(dependency, resolved) in checks.iter() {
            if let Some(resolved) = resolved {
                validate_visibility_edge(target, "definition_deps", resolved, diagnostics);
            } else {
                diagnostics.push(missing_dependency_diagnostic(
                    target,
                    "definition_deps",
                    dependency,
                    targets.target_ids(),
                ));
            }
        }
        if target.deferred.is_some() {
            for dependency in target
                .deps
                .iter()
                .chain(target.dependency_edges.values().flatten())
            {
                if !targets.contains_target(dependency.as_str()) {
                    diagnostics.push(missing_dependency_diagnostic(
                        target,
                        "deps",
                        dependency,
                        targets.target_ids(),
                    ));
                }
            }
            continue;
        }
        let schema = schemas.get(target.kind.as_str()).copied();
        // The conventional top-level `deps` field maps to the edge named "deps".
        // When a kind declares its dependency edge under another name and has no
        // "deps" edge, accept any edge's providers so dependencies placed in the
        // default field are not rejected outright.
        let deps_edge =
            schema.and_then(|schema| schema.deps.iter().find(|edge| edge.name == "deps"));
        let deps_accepted = match deps_edge {
            Some(edge) => edge.expected_providers.iter().collect::<BTreeSet<_>>(),
            None => schema
                .into_iter()
                .flat_map(|schema| &schema.deps)
                .flat_map(|edge| &edge.expected_providers)
                .collect::<BTreeSet<_>>(),
        };
        validate_dependency_role(
            target,
            "deps",
            &target.deps,
            &deps_accepted,
            schema.is_some_and(|schema| schema.deps.iter().any(|edge| edge.name == "deps")),
            false,
            targets,
            schemas,
            diagnostics,
        );
        for (role, dependencies) in &target.dependency_edges {
            let role_schema =
                schema.and_then(|schema| schema.deps.iter().find(|edge| edge.name == *role));
            // Graph loading attaches `unsupported_source_target` to the target.
            if role == crate::SOURCES_ROLE && role_schema.is_none() && schema.is_some() {
                continue;
            }
            let accepted = role_schema
                .into_iter()
                .flat_map(|edge| &edge.expected_providers)
                .collect::<BTreeSet<_>>();
            validate_dependency_role(
                target,
                role,
                dependencies,
                &accepted,
                role_schema.is_some(),
                role_schema.is_some_and(|role| role.attribute),
                targets,
                schemas,
                diagnostics,
            );
        }
    }
}

/// Names the target kinds whose targets emit one of the `accepted` providers.
fn providing_kinds_repair(
    accepted: &BTreeSet<&String>,
    schemas: &HashMap<&str, &TargetKindSchema>,
) -> String {
    let mut kinds = schemas
        .values()
        .filter(|schema| {
            schema
                .providers
                .iter()
                .any(|provider| accepted.contains(provider))
        })
        .map(|schema| format!("`{}`", schema.kind))
        .collect::<Vec<_>>();
    kinds.sort();
    let shown = kinds.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
    if kinds.is_empty() {
        "No loaded target kind emits an accepted provider".to_string()
    } else if kinds.len() > 8 {
        format!(
            "Target kinds that emit an accepted provider: {shown}, and {} more",
            kinds.len() - 8
        )
    } else {
        format!("Target kinds that emit an accepted provider: {shown}")
    }
}

/// Describes `target` depending on `dependency_id`, which no target in
/// `known_ids` declares. Manifest labels without `./` resolve from the project
/// root, so the repair names the package-relative spelling when it exists.
pub fn missing_dependency_diagnostic<'a>(
    target: &GraphTarget,
    role: &str,
    dependency_id: &str,
    known_ids: impl IntoIterator<Item = &'a str>,
) -> Diagnostic {
    missing_dependency_diagnostic_at(
        target,
        &role_attribute(role, false),
        dependency_id,
        known_ids,
    )
}

/// Where a manifest writes the dependencies of `role`.
fn role_attribute(role: &str, attribute_role: bool) -> String {
    if role == "deps" || role == crate::SOURCES_ROLE || attribute_role {
        role.to_string()
    } else {
        format!("dependencies.{role}")
    }
}

fn missing_dependency_diagnostic_at<'a>(
    target: &GraphTarget,
    attribute: &str,
    dependency_id: &str,
    known_ids: impl IntoIterator<Item = &'a str>,
) -> Diagnostic {
    let attribute = attribute.to_string();
    if target.kind == "script" {
        return Diagnostic::new(
            "missing_script",
            format!(
                "`{dependency_id}`, which target `{}` names, is not a script",
                target.label.id
            ),
        )
        .with_target(&target.label.id)
        .with_attribute(&attribute)
        .with_repair(format!(
            "Set `path` to a file that exists and starts with `#!`, such as `scripts/build.sh`. Without `./`, the path starts at the project root, so `{dependency_id}` is a file there"
        ));
    }
    let name = dependency_id.rsplit('/').next().unwrap_or(dependency_id);
    let in_package = crate::target_id(&target.label.package, dependency_id);
    let package_prefix = format!("{}/", target.label.package);
    let mut package_relative = false;
    let mut same_name = Vec::new();
    let mut same_package = Vec::new();
    for id in known_ids {
        if id == target.label.id {
            continue;
        }
        if !target.label.package.is_empty() && id == in_package {
            package_relative = true;
        } else if id.rsplit('/').next() == Some(name) {
            same_name.push(id.to_string());
        } else if let Some(rest) = id
            .strip_prefix(&package_prefix)
            .filter(|rest| !rest.contains('/'))
        {
            same_package.push(format!("./{rest}"));
        } else if target.label.package.is_empty() && !id.contains('/') {
            same_package.push(id.to_string());
        }
    }
    same_name.sort();
    same_package.sort();
    let mut diagnostic = Diagnostic::new(
        "missing_dependency",
        format!(
            "target `{}` depends on missing target `{dependency_id}`",
            target.label.id
        ),
    )
    .with_target(&target.label.id)
    .with_attribute(&attribute);
    if package_relative {
        diagnostic = diagnostic.with_repair(format!(
            "Labels without `./` resolve from the project root; write `./{dependency_id}` for `{in_package}`"
        ));
    }
    if !same_name.is_empty() {
        diagnostic =
            diagnostic.with_repair(format!("Targets named `{name}`: {}", shortlist(&same_name)));
    } else if !package_relative && !same_package.is_empty() {
        diagnostic = diagnostic.with_repair(format!(
            "Targets in the same package: {}",
            shortlist(&same_package)
        ));
    }
    diagnostic.with_repair(format!(
        "Declare target `{dependency_id}` or remove it from `{attribute}`"
    ))
}

fn shortlist(ids: &[String]) -> String {
    let shown = ids.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    match ids.len() {
        0..=5 => shown,
        count => format!("{shown}, and {} more", count - 5),
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_dependency_role(
    target: &GraphTarget,
    role: &str,
    dependencies: &[String],
    accepted: &BTreeSet<&String>,
    role_declared: bool,
    attribute_role: bool,
    targets: &impl TargetIndex,
    schemas: &HashMap<&str, &TargetKindSchema>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let attribute = role_attribute(role, attribute_role);
    for dependency_id in dependencies {
        let Some(dependency) = targets.get_target(dependency_id.as_str()) else {
            diagnostics.push(missing_dependency_diagnostic_at(
                target,
                &attribute,
                dependency_id,
                targets.target_ids(),
            ));
            continue;
        };
        if !role_declared && role != "deps" {
            continue;
        }
        if role_declared && accepted.is_empty() {
            continue;
        }
        if accepted.is_empty() {
            diagnostics.push(
                Diagnostic::new(
                    "unexpected_dependency",
                    format!("target kind `{}` does not accept dependencies", target.kind),
                )
                .with_target(&target.label.id)
                .with_attribute(&attribute)
                .with_repair(format!("Remove `{dependency_id}` from `{attribute}`")),
            );
            continue;
        }
        if !dependency
            .providers
            .iter()
            .any(|provider| accepted.contains(provider))
        {
            diagnostics.push(
                Diagnostic::new(
                    "incompatible_dependency_provider",
                    format!(
                        "dependency `{dependency_id}` provides [{}], but target `{}` accepts [{}]",
                        dependency.providers.join(", "),
                        target.label.id,
                        accepted
                            .iter()
                            .map(|provider| provider.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
                .with_target(&target.label.id)
                .with_attribute(&attribute)
                .with_repair(format!(
                    "Replace `{dependency_id}` with a target that emits an accepted provider"
                ))
                .with_repair(providing_kinds_repair(accepted, schemas)),
            );
        }
    }
}

fn validate_visibility(
    graph: &[&GraphTarget],
    schemas: &HashMap<&str, &TargetKindSchema>,
    targets: &impl TargetIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for target in graph {
        for entry in &target.visibility {
            if visibility_entry_is_valid(&target.label.package, entry) {
                continue;
            }
            diagnostics.push(
                Diagnostic::new(
                    "invalid_visibility",
                    format!(
                        "target `{}` has invalid visibility entry `{entry}`",
                        target.label.id
                    ),
                )
                .with_target(&target.label.id)
                .with_attribute("visibility")
                .with_repair(
                    "Use `public`, `private`, an exact target such as `tools/Generator`, a package entry such as `package:apps`, or a subtree entry such as `subtree:apps`",
                ),
            );
        }
    }

    for consumer in graph {
        validate_consumer_visibility(consumer, schemas, targets, diagnostics);
    }
}

fn validate_consumer_visibility(
    consumer: &GraphTarget,
    schemas: &HashMap<&str, &TargetKindSchema>,
    targets: &impl TargetIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    validate_visibility_edges(consumer, "deps", &consumer.deps, targets, diagnostics);
    for (role, dependencies) in &consumer.dependency_edges {
        let attribute_role = schemas.get(consumer.kind.as_str()).is_some_and(|schema| {
            schema
                .deps
                .iter()
                .any(|edge| edge.name == *role && edge.attribute)
        });
        validate_visibility_edges(
            consumer,
            &role_attribute(role, attribute_role),
            dependencies,
            targets,
            diagnostics,
        );
    }
}

/// Record each dependency a target is not allowed to see on that target, so
/// building, running, or testing it fails as Bazel's analysis does.
pub(crate) fn attach_visibility_diagnostics(
    graph: &mut [GraphTarget],
    schemas: &[TargetKindSchema],
) {
    let schema_index = schemas
        .iter()
        .map(|schema| (schema.kind.as_str(), schema))
        .collect::<HashMap<_, _>>();
    let found = {
        let index = graph
            .iter()
            .map(|target| (target.label.id.as_str(), target))
            .collect::<BTreeMap<_, _>>();
        graph
            .iter()
            .map(|consumer| {
                let mut diagnostics = Vec::new();
                validate_consumer_visibility(consumer, &schema_index, &index, &mut diagnostics);
                diagnostics
            })
            .collect::<Vec<_>>()
    };
    for (target, diagnostics) in graph.iter_mut().zip(found) {
        for diagnostic in diagnostics {
            if !target.diagnostics.contains(&diagnostic) {
                target.diagnostics.push(diagnostic);
            }
        }
    }
}

fn validate_visibility_edges<'a>(
    consumer: &GraphTarget,
    attribute: &str,
    dependency_ids: impl IntoIterator<Item = &'a String>,
    targets: &impl TargetIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for dependency_id in dependency_ids {
        let Some(dependency) = targets.get_target(dependency_id.as_str()) else {
            continue;
        };
        validate_visibility_edge(consumer, attribute, dependency, diagnostics);
    }
}

fn validate_visibility_edge(
    consumer: &GraphTarget,
    attribute: &str,
    dependency: &GraphTarget,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if dependency_is_visible_to(dependency, consumer) {
        return;
    }
    diagnostics.push(
        Diagnostic::new(
            "dependency_not_visible",
            format!(
                "target `{}` cannot depend on `{}` because the dependency is not visible to it",
                consumer.label.id, dependency.label.id
            ),
        )
        .with_target(&consumer.label.id)
        .with_attribute(attribute)
        .with_repair(format!(
            "Add `{}` to target `{}` visibility, or remove the dependency",
            visibility_repair_for(consumer),
            dependency.label.id
        )),
    );
}

pub(crate) fn visibility_entry_is_valid(package: &str, entry: &str) -> bool {
    if matches!(entry, "public" | "private") {
        return true;
    }
    if let Some(prefix) = entry.strip_prefix("subtree:") {
        return !prefix.is_empty() && valid_package_pattern(prefix);
    }
    if let Some(prefix) = entry.strip_prefix("package:") {
        return valid_package_pattern(prefix);
    }
    crate::normalize_manifest_target(package, entry).is_ok()
}

fn valid_package_pattern(value: &str) -> bool {
    !value.starts_with('/')
        && !value.ends_with('/')
        && value
            .split('/')
            .all(|component| !component.is_empty() && component != "." && component != "..")
}

fn dependency_is_visible_to(dependency: &GraphTarget, consumer: &GraphTarget) -> bool {
    if dependency.visibility.is_empty()
        || dependency.visibility.iter().any(|entry| entry == "public")
    {
        return true;
    }
    dependency.visibility.iter().any(|entry| {
        if entry == "private" {
            return dependency.label.package == consumer.label.package;
        }
        if let Some(package) = entry.strip_prefix("package:") {
            return consumer.label.package == package;
        }
        if let Some(package) = entry.strip_prefix("subtree:") {
            return consumer.label.package == package
                || consumer
                    .label
                    .package
                    .strip_prefix(package)
                    .is_some_and(|rest| rest.starts_with('/'));
        }
        crate::normalize_manifest_target(&dependency.label.package, entry)
            .is_ok_and(|target| target == consumer.label.declared_id())
    })
}

fn visibility_repair_for(consumer: &GraphTarget) -> String {
    if consumer.label.package.is_empty() {
        consumer.label.name.clone()
    } else {
        format!("package:{}", consumer.label.package)
    }
}

fn validate_cycles<'a>(
    graph: &[&'a GraphTarget],
    targets: &'a impl TargetIndex,
    known_acyclic: &dyn Fn(&str) -> bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut complete = FxHashSet::<&'a str>::with_capacity_and_hasher(
        targets
            .target_len()
            .min(graph.len().saturating_mul(8).max(64)),
        rustc_hash::FxBuildHasher,
    );
    // Shared `definition_deps` `Arc`s whose members have all been visited
    // without encountering any active cycle on the DFS stack. Because
    // `complete`, `known_acyclic`, and missing-target status are monotonic
    // during one validation pass, revisiting the same `Arc` is a no-op.
    let mut complete_def_deps = FxHashSet::<usize>::default();
    let mut stack = Vec::<&'a str>::new();
    let mut on_stack = FxHashSet::<&'a str>::default();
    for target in graph {
        visit_target(
            target.label.id.as_str(),
            targets,
            known_acyclic,
            &mut stack,
            &mut on_stack,
            &mut complete,
            &mut complete_def_deps,
            diagnostics,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn visit_target<'a>(
    target_id: &'a str,
    targets: &'a impl TargetIndex,
    known_acyclic: &dyn Fn(&str) -> bool,
    stack: &mut Vec<&'a str>,
    on_stack: &mut FxHashSet<&'a str>,
    complete: &mut FxHashSet<&'a str>,
    complete_def_deps: &mut FxHashSet<usize>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if complete.contains(target_id) || known_acyclic(target_id) {
        return;
    }
    if on_stack.contains(target_id) {
        let position = stack
            .iter()
            .position(|candidate| *candidate == target_id)
            .expect("on_stack tracks stack members");
        let mut cycle = stack[position..]
            .iter()
            .map(|id| (*id).to_string())
            .collect::<Vec<_>>();
        cycle.push(target_id.to_string());
        diagnostics.push(
            Diagnostic::new(
                "dependency_cycle",
                format!("dependency cycle: {}", cycle.join(" -> ")),
            )
            .with_target(target_id)
            .with_attribute("deps")
            .with_repair("Remove or redirect one dependency edge in the cycle"),
        );
        return;
    }
    let Some(target) = targets.get_target(target_id) else {
        return;
    };
    stack.push(target_id);
    on_stack.insert(target_id);
    for dependency in target
        .deps
        .iter()
        .chain(target.dependency_edges.values().flatten())
    {
        visit_target(
            dependency.as_str(),
            targets,
            known_acyclic,
            stack,
            on_stack,
            complete,
            complete_def_deps,
            diagnostics,
        );
    }
    if !target.definition_deps.is_empty() {
        let def_ptr = Arc::as_ptr(&target.definition_deps) as usize;
        if !complete_def_deps.contains(&def_ptr) {
            let diagnostics_before = diagnostics.len();
            for dependency in target.definition_deps.iter() {
                visit_target(
                    dependency.as_str(),
                    targets,
                    known_acyclic,
                    stack,
                    on_stack,
                    complete,
                    complete_def_deps,
                    diagnostics,
                );
            }
            if diagnostics.len() == diagnostics_before {
                complete_def_deps.insert(def_ptr);
            }
        }
    }
    stack.pop();
    on_stack.remove(target_id);
    complete.insert(target_id);
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn write_visibility_workspace(root: &Path, visibility: &str) {
        std::fs::create_dir_all(root.join("modules")).unwrap();
        std::fs::create_dir_all(root.join("packages/lib")).unwrap();
        std::fs::create_dir_all(root.join("apps/client")).unwrap();
        std::fs::write(
            root.join("modules/visibility.star"),
            r#"library = target_kind(
    docs = "Library",
    providers = ["library"],
)

consumer = target_kind(
    docs = "Consumer",
    deps = [dep("deps", ["library"], "Libraries")],
)
"#,
        )
        .unwrap();
        std::fs::write(
            root.join("struo.star"),
            format!(
                r#"load("modules/visibility.star", "consumer", "library")

def lib():
    library(name = "Library", visibility = [{visibility}])

def client():
    consumer(name = "Client", deps = ["packages/lib/Library"])

directory("packages/lib", lib)
directory("apps/client", client)
"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn shared_definition_dependencies_still_check_each_consumer() {
        let tmp = TempDir::new().unwrap();
        write_visibility_workspace(tmp.path(), "\"apps/client/Client\"");
        let mut graph = load_graph_workspace(tmp.path()).unwrap();
        let client = graph.iter_mut().find(|t| t.label.name == "Client").unwrap();
        client.definition_deps = Arc::new(vec![
            Arc::new("packages/lib/Library".into()),
            Arc::new("missing".into()),
        ]);
        client.deps.clear();
        let mut other = client.clone();
        other.label.name = "Other".into();
        other.label.id = "apps/client/Other".into();
        graph.push(other);
        let diagnostics = validate_workspace_graph(tmp.path(), &graph).unwrap();
        let hidden = diagnostics
            .iter()
            .filter(|d| d.code == "dependency_not_visible")
            .map(|d| d.target.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(hidden, [Some("apps/client/Other")]);
        assert_eq!(
            diagnostics
                .iter()
                .filter(|d| d.code == "missing_dependency")
                .count(),
            2
        );
    }

    #[test]
    fn private_targets_reject_cross_package_dependencies() {
        let tmp = TempDir::new().unwrap();
        write_visibility_workspace(tmp.path(), "\"private\"");

        let diagnostics = validate_workspace(tmp.path()).unwrap();
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "dependency_not_visible")
            .expect("visibility diagnostic");

        assert_eq!(diagnostic.target.as_deref(), Some("apps/client/Client"));
        assert!(diagnostic.repairs[0].contains("package:apps/client"));

        // Building the consumer fails on the target's own diagnostics.
        let graph = load_graph_workspace(tmp.path()).unwrap();
        let codes = |name: &str| {
            graph
                .iter()
                .find(|target| target.label.name == name)
                .unwrap()
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(codes("Client"), ["dependency_not_visible"]);
        assert!(codes("Library").is_empty());
    }

    #[test]
    fn package_visibility_allows_matching_consumers() {
        let tmp = TempDir::new().unwrap();
        write_visibility_workspace(tmp.path(), "\"package:apps/client\"");

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "dependency_not_visible"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn reports_missing_dependencies_and_sources() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("app")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"def app():
    android_binary(
        name = "App",
        srcs = ["src/**/*.kt"],
        deps = ["./Missing"],
        application_id = "dev.struo.app",
    )

directory("app", app)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "missing_dependency"));
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "missing_source"));
    }

    #[test]
    fn missing_dependency_repairs_name_the_label_to_write() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("app")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"def app():
    zig_library(
        name = "ws",
        srcs = ["ws.zig"],
        main = "ws.zig",
    )

    zig_library(
        name = "math",
        srcs = ["math.zig"],
        deps = ["math"],
        main = "math.zig",
    )

    zig_library(
        name = "tests",
        srcs = ["test.zig"],
        deps = ["ws"],
        main = "test.zig",
    )

directory("app", app)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();
        let repairs = |target: &str| {
            diagnostics
                .iter()
                .find(|diagnostic| {
                    diagnostic.code == "missing_dependency"
                        && diagnostic.target.as_deref() == Some(target)
                })
                .unwrap_or_else(|| panic!("{target}: {diagnostics:?}"))
                .repairs
                .clone()
        };

        assert_eq!(
            repairs("app/tests"),
            vec![
                "Labels without `./` resolve from the project root; write `./ws` for `app/ws`"
                    .to_string(),
                "Declare target `ws` or remove it from `deps`".to_string(),
            ]
        );
        assert_eq!(
            repairs("app/math"),
            vec![
                "Targets in the same package: ./tests, ./ws".to_string(),
                "Declare target `math` or remove it from `deps`".to_string(),
            ]
        );
    }

    #[test]
    fn nested_targets_validate_runtime_sources_from_the_workspace_root() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("Demos/App")).unwrap();
        std::fs::create_dir_all(tmp.path().join(".struo/packages/Library")).unwrap();
        std::fs::write(tmp.path().join(".struo/packages/Library/Source.swift"), "").unwrap();
        std::fs::write(tmp.path().join("Demos/App/Local.swift"), "").unwrap();
        std::fs::write(tmp.path().join("RootOnly.swift"), "").unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"def Demos_App():
    apple_library(
        name = "Library",
        srcs = [
            ".struo/packages/Library/Source.swift",
            "Local.swift",
            "RootOnly.swift",
            ".struo/packages/Missing.swift",
        ],
        platform = "macos",
    )

directory("Demos/App", Demos_App)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();
        let missing = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "missing_source")
            .collect::<Vec<_>>();
        assert_eq!(missing.len(), 2, "{diagnostics:?}");
        assert!(missing
            .iter()
            .any(|diagnostic| diagnostic.message.contains("RootOnly.swift")));
        assert!(missing
            .iter()
            .any(|diagnostic| diagnostic.message.contains(".struo/packages/Missing.swift")));
    }

    #[test]
    fn source_validation_uses_analysis_glob_semantics() {
        let tmp = TempDir::new().unwrap();
        for directory in [
            "pkg/a/config",
            "pkg/b/config",
            "pkg/c/config",
            ".struo/a/config",
        ] {
            std::fs::create_dir_all(tmp.path().join(directory)).unwrap();
            std::fs::write(tmp.path().join(directory).join("value.txt"), "source").unwrap();
        }
        std::fs::create_dir_all(tmp.path().join(".struo/links")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            "../../pkg/a/config/value.txt",
            tmp.path().join(".struo/links/value.txt"),
        )
        .unwrap();
        #[cfg(not(unix))]
        std::fs::write(tmp.path().join(".struo/links/value.txt"), "source").unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"def pkg():
    script(
        name = "Probe",
        srcs = [
            "a/config/value.txt",
            "[a/b]/config/*.txt",
            "[d/e]/config/*.txt",
            ".struo/[a/b]/config/*.txt",
            ".struo/links/*.txt",
        ],
        path = "build.sh",
    )

directory("pkg", pkg)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();
        let missing = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "missing_source")
            .collect::<Vec<_>>();
        assert_eq!(missing.len(), 1, "{diagnostics:?}");
        assert!(missing[0].message.contains("[d/e]/config/*.txt"));
        assert!(missing[0].message.contains("matches no files"));
    }

    #[test]
    fn accepts_a_complete_script_graph() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("build.sh"), "#!/bin/sh\ntrue\n").unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"script(
    name = "Build",
    path = "build.sh",
)
"#,
        )
        .unwrap();

        assert!(validate_workspace(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn reports_schema_diagnostics_with_canonical_target_ids() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("app/src")).unwrap();
        std::fs::write(tmp.path().join("app/src/Main.kt"), "class Main").unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"def app():
    android_binary(
        name = "App",
        srcs = ["src/**/*.kt"],
    )

directory("app", app)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "missing_required_attr"
                && diagnostic.target.as_deref() == Some("app/App")
                && diagnostic.attribute.as_deref() == Some("application_id")
        }));
    }

    #[test]
    fn named_dependency_roles_check_their_own_provider_contract() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("modules")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"load("modules/roles.star", "normal", "consumer")

modules(
    paths = ["modules/*.star"],
)

normal(
    name = "Library",
)

normal(
    name = "Plugin",
)

consumer(
    name = "Root",
    deps = ["./Library"],
    dependencies = {"plugins": ["./Plugin"]},
)
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("modules/roles.star"),
            r#"normal = target_kind(
    docs = "Normal provider",
    attrs = [],
    deps = [],
    providers = ["normal_provider"],
    verbs = [],
)

consumer = target_kind(
    docs = "Consumes separate dependency roles",
    attrs = [],
    deps = [
        dep("deps", ["normal_provider"], "Normal dependencies"),
        dep("plugins", ["plugin_provider"], "Compiler plugins"),
    ],
    providers = [],
    verbs = [],
)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "incompatible_dependency_provider")
            .expect("named-role provider mismatch");
        assert_eq!(diagnostic.target.as_deref(), Some("Root"));
        assert_eq!(
            diagnostic.attribute.as_deref(),
            Some("dependencies.plugins")
        );
        assert!(diagnostic.message.contains("plugin_provider"));
    }

    #[test]
    fn declared_untyped_dependency_roles_accept_existing_targets() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir(tmp.path().join("modules")).unwrap();
        std::fs::write(
            tmp.path().join("modules/roles.star"),
            r#"
plain = target_kind()
untyped = target_kind(deps = [dep("deps", []), dep("tools", [])])
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"load("modules/roles.star", "plain", "untyped")

modules(
    paths = ["modules/*.star"],
)

plain(
    name = "input",
)

untyped(
    name = "consumer",
    deps = ["./input"],
    dependencies = {"tools": ["./input"]},
)
"#,
        )
        .unwrap();
        assert!(validate_workspace(tmp.path()).unwrap().is_empty());
        let source = std::fs::read_to_string(tmp.path().join("struo.star")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            source.replace("untyped", "plain"),
        )
        .unwrap();
        assert!(validate_workspace(tmp.path())
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic.code == "unexpected_dependency"));
    }

    #[test]
    fn unknown_dependency_role_does_not_duplicate_provider_diagnostic() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("modules")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"load("modules/roles.star", "normal", "consumer")

modules(
    paths = ["modules/*.star"],
)

normal(
    name = "Library",
)

consumer(
    name = "Root",
    dependencies = {"plugins": ["./Library"]},
)
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("modules/roles.star"),
            r#"normal = target_kind(
    docs = "Normal provider",
    attrs = [],
    deps = [],
    providers = ["normal_provider"],
    verbs = [],
)

consumer = target_kind(
    docs = "Consumes normal dependencies",
    attrs = [],
    deps = [dep("deps", ["normal_provider"], "Normal dependencies")],
    providers = [],
    verbs = [],
)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "unknown_dependency_role"));
        assert!(!diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "unexpected_dependency"
                && diagnostic.attribute.as_deref() == Some("dependencies.plugins")
        }));
    }

    #[test]
    fn target_attributes_reference_existing_workspace_targets() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("modules")).unwrap();
        std::fs::write(
            tmp.path().join("struo.star"),
            r#"load("modules/targets.star", "plain", "consumer")

modules(
    paths = ["modules/*.star"],
)

plain(
    name = "Present",
)

consumer(
    name = "Valid",
    peer = "./Present",
)

consumer(
    name = "Invalid",
    peer = "./Missing",
)
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("modules/targets.star"),
            r#"plain = target_kind(
    docs = "Plain target",
    attrs = [],
    deps = [],
    providers = [],
    verbs = [],
)

consumer = target_kind(
    docs = "References another target",
    attrs = [attr("peer", "target", required = True, docs = "Referenced peer")],
    deps = [],
    providers = [],
    verbs = [],
)
"#,
        )
        .unwrap();

        let diagnostics = validate_workspace(tmp.path()).unwrap();

        let missing = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "missing_target_attribute")
            .collect::<Vec<_>>();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].target.as_deref(), Some("Invalid"));
        assert_eq!(missing[0].attribute.as_deref(), Some("peer"));
        assert_eq!(
            missing[0].repairs,
            vec!["Declare target `Missing` or update `target.attrs.peer`"]
        );
    }

    #[test]
    fn expansion_validation_checks_dependent_edges_without_rechecking_unchanged_sources() {
        let tmp = TempDir::new().unwrap();
        let schemas = vec![
            TargetKindSchema {
                kind: "lib".into(),
                docs: String::new(),
                attrs: Vec::new(),
                has_resolver: false,
                resolver_metadata_only: false,
                lock: None,
                lock_per_target: false,
                lock_name_fold: None,
                has_impl: false,
                accepts_ready_dependencies: false,
                deps: vec![crate::DepSchema {
                    name: "deps".into(),
                    expected_providers: vec!["good".into()],
                    docs: String::new(),
                    min_count: 0,
                    max_count: None,
                    waits: true,
                    attribute: false,
                    forwards: false,
                    inherits: false,
                    host: false,
                    default_verb: None,
                    label_filter: None,
                }],
                providers: vec!["good".into()],
                verbs: Vec::new(),
                tools: Vec::new(),
                source_references: Vec::new(),
                examples: Vec::new(),
            },
            TargetKindSchema {
                kind: "other".into(),
                docs: String::new(),
                attrs: Vec::new(),
                has_resolver: false,
                resolver_metadata_only: false,
                lock: None,
                lock_per_target: false,
                lock_name_fold: None,
                has_impl: false,
                accepts_ready_dependencies: false,
                deps: Vec::new(),
                providers: vec!["wrong".into()],
                verbs: Vec::new(),
                tools: Vec::new(),
                source_references: Vec::new(),
                examples: Vec::new(),
            },
        ];
        let mut dep: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "pkg", "name": "dep", "id": "pkg/dep"},
            "kind": "other",
            "providers": ["wrong"],
            "visibility": ["private"],
            "verbs": []
        }))
        .unwrap();
        dep.deps = vec!["app/consumer".into()];
        let consumer: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "app", "name": "consumer", "id": "app/consumer"},
            "kind": "lib",
            "deps": ["pkg/dep"],
            "srcs": ["does-not-exist.rs"],
            "providers": ["good"],
            "verbs": []
        }))
        .unwrap();
        let targets = BTreeMap::from([
            (dep.label.id.as_str(), &dep),
            (consumer.label.id.as_str(), &consumer),
        ]);
        let diagnostics = validate_expansion_targets(
            tmp.path(),
            &targets,
            &[&dep],
            &[&consumer],
            &schemas,
            &|_| false,
        );
        let codes = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect::<Vec<_>>();
        assert!(
            codes.contains(&"incompatible_dependency_provider"),
            "{codes:?}"
        );
        assert!(codes.contains(&"dependency_not_visible"), "{codes:?}");
        assert!(codes.contains(&"dependency_cycle"), "{codes:?}");
        assert!(
            !codes.contains(&"missing_source"),
            "unchanged dependent sources should not be re-checked: {codes:?}"
        );
    }

    #[test]
    fn validate_cycles_handles_shared_definition_deps_acyclic_and_cyclic() {
        let make = |id: &str, deps: &[&str], def_deps: Arc<Vec<Arc<String>>>| -> GraphTarget {
            let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
                "label": {"package": "", "name": id, "id": id},
                "kind": "lib",
                "deps": deps,
                "verbs": []
            }))
            .unwrap();
            target.definition_deps = def_deps;
            target
        };

        // Shared acyclic definition_deps across multiple consumers emits no cycle diagnostic.
        let acyclic_defs = Arc::new(vec![Arc::new("leaf".to_string())]);
        let leaf = make("leaf", &[], Arc::default());
        let first = make("first", &[], Arc::clone(&acyclic_defs));
        let second = make("second", &[], Arc::clone(&acyclic_defs));
        let acyclic_map = BTreeMap::from([("leaf", &leaf), ("first", &first), ("second", &second)]);
        let mut acyclic_diags = Vec::new();
        validate_cycles(
            &[&leaf, &first, &second],
            &acyclic_map,
            &|_| false,
            &mut acyclic_diags,
        );
        assert!(acyclic_diags.is_empty(), "{acyclic_diags:?}");

        // Shared definition_deps participating in a cycle still reports dependency_cycle.
        let cyclic_defs = Arc::new(vec![Arc::new("root".to_string())]);
        let root = make("root", &["mid"], Arc::default());
        let mid = make("mid", &[], Arc::clone(&cyclic_defs));
        let peer = make("peer", &[], Arc::clone(&cyclic_defs));
        let cyclic_map = BTreeMap::from([("root", &root), ("mid", &mid), ("peer", &peer)]);
        let mut cyclic_diags = Vec::new();
        validate_cycles(
            &[&root, &mid, &peer],
            &cyclic_map,
            &|_| false,
            &mut cyclic_diags,
        );
        assert!(
            cyclic_diags.iter().any(|d| d.code == "dependency_cycle"),
            "expected dependency_cycle diagnostic, got {cyclic_diags:?}"
        );
    }
}
