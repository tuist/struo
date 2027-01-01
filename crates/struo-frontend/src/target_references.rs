//! Target references written where a manifest also accepts files.
//!
//! An entry of `srcs` that names a target in the graph becomes a dependency in
//! the `srcs` role when the graph loads. Every entry of an attribute whose
//! kind declares a same-named dependency role with `attribute = True` names a
//! target and becomes a dependency in that role. A target whose kind
//! declares a role with `forwards = True` stands for the targets in it, so
//! dependents and the command line reach those targets instead. A target whose
//! kind declares a role with `inherits = True` also depends on the
//! dependencies of the targets in it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::error::{Error, Result};
use crate::graph::TargetKindSchema;
use crate::target::{AttrValue, Target};

/// The dependency role that `srcs` target references join.
pub const SOURCES_ROLE: &str = "srcs";

/// Hidden attribute recording where target references sat among a target's
/// `srcs`, so their files reach the target in `srcs` order, as in Bazel. Each
/// entry is a source pattern or a map holding the referenced target's id.
pub const SOURCES_ORDER_ATTR: &str = "_srcs_order";

fn source_ref(id: &str) -> AttrValue {
    AttrValue::Map([("target".to_string(), AttrValue::String(id.to_string()))].into())
}

/// The provider a role must accept for its entries to be files or targets.
pub const FILES_PROVIDER: &str = "files";

/// Forwarding chains longer than this are reported as a cycle.
const MAX_FORWARDING_DEPTH: usize = 64;

/// Whether `entry` uses glob syntax, which a target reference never does.
#[must_use]
pub fn has_glob_syntax(entry: &str) -> bool {
    entry.contains(['*', '?', '['])
}

/// The target id a file-or-target entry of `package` spells, when it could
/// name one. A bare name without `/` names a target of `package`, as file
/// entries do and as Bazel's `srcs = ["gen"]` does.
#[must_use]
pub fn entry_target_id(package: &str, entry: &str) -> Option<String> {
    if has_glob_syntax(entry) {
        return None;
    }
    if !entry.contains('/') && !entry.starts_with('.') {
        return crate::normalize_manifest_target(package, &format!("./{entry}")).ok();
    }
    crate::normalize_manifest_target(package, entry).ok()
}

/// Move target references out of `srcs` and attribute roles into dependency
/// edges, then point dependents of forwarding targets at what they stand for.
pub(crate) fn link_target_references(
    root: &Path,
    targets: &mut [Target],
    schemas: &[TargetKindSchema],
    loading: &mut crate::LoadingInputs,
) -> Result<()> {
    let ids = targets.iter().map(Target::id).collect::<HashSet<_>>();
    let schemas = schemas
        .iter()
        .map(|schema| (schema.kind.as_str(), schema))
        .collect::<HashMap<_, _>>();
    for target in targets.iter_mut() {
        link_sources(root, target, &ids, loading)?;
        if let Some(schema) = schemas.get(target.kind.as_str()) {
            link_attribute_roles(target, schema);
        }
    }
    finish_linking(targets, &schemas)
}

pub(crate) fn finish_linking(
    targets: &mut [Target],
    schemas: &HashMap<&str, &TargetKindSchema>,
) -> Result<()> {
    select_role_targets(targets, schemas);
    inherit_dependencies(targets, schemas);
    forward_dependencies(targets, schemas)
}

/// The edges of `target` in `role`, where the `deps` role is `target.deps`.
fn role_edges<'a>(target: &'a Target, role: &str) -> Option<&'a Vec<String>> {
    if role == "deps" {
        Some(&target.deps)
    } else {
        target.dependency_edges.get(role)
    }
}

/// Give each target whose kind declares an `inherits` role the dependencies
/// of the targets in that role, one level deep, in the roles its own kind
/// declares. Inherited edges come before the target's own.
fn inherit_dependencies(targets: &mut [Target], schemas: &HashMap<&str, &TargetKindSchema>) {
    let plans = targets
        .iter()
        .enumerate()
        .filter_map(|(index, target)| {
            let schema = schemas.get(target.kind.as_str())?;
            let named = schema
                .deps
                .iter()
                .filter(|role| role.inherits)
                .filter_map(|role| role_edges(target, &role.name))
                .flatten()
                .cloned()
                .collect::<Vec<_>>();
            (!named.is_empty()).then_some((index, named))
        })
        .collect::<Vec<_>>();
    if plans.is_empty() {
        return;
    }
    let index_by_id = targets
        .iter()
        .enumerate()
        .map(|(index, target)| (target.id(), index))
        .collect::<HashMap<_, _>>();
    for (index, named) in plans {
        let dependent = &targets[index];
        let id = dependent.id();
        let Some(schema) = schemas.get(dependent.kind.as_str()) else {
            continue;
        };
        let mut inherited: Vec<(String, Vec<String>)> = Vec::new();
        for role in &schema.deps {
            let mut edges = Vec::new();
            for source in named.iter().filter_map(|named| index_by_id.get(named)) {
                for edge in role_edges(&targets[*source], &role.name)
                    .into_iter()
                    .flatten()
                {
                    if *edge != id && !named.contains(edge) && !edges.contains(edge) {
                        edges.push(edge.clone());
                    }
                }
            }
            if !edges.is_empty() {
                inherited.push((role.name.clone(), edges));
            }
        }
        let dependent = &mut targets[index];
        for (role, mut edges) in inherited {
            let own = if role == "deps" {
                &mut dependent.deps
            } else {
                dependent.dependency_edges.entry(role).or_default()
            };
            for edge in std::mem::take(own) {
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
            *own = edges;
        }
    }
}

/// The target a file-or-target `entry` of `target` refers to: one that exists
/// in the graph, is not `target` itself, and is not shadowed by a file of the
/// same path, which validation reports as ambiguous instead.
fn referenced_target(
    root: &Path,
    target: &Target,
    entry: &str,
    ids: &HashSet<String>,
    loading: &mut crate::LoadingInputs,
) -> Result<Option<String>> {
    let Some(id) = entry_target_id(&target.package, entry) else {
        return Ok(None);
    };
    if !ids.contains(&id) || id == target.id() {
        return Ok(None);
    }
    let path = root.join(&target.package).join(entry);
    if loading.path_exists(&path)? && path.is_file() {
        return Ok(None);
    }
    Ok(Some(id))
}

pub(crate) fn link_sources(
    root: &Path,
    target: &mut Target,
    ids: &HashSet<String>,
    loading: &mut crate::LoadingInputs,
) -> Result<()> {
    let mut kept = Vec::with_capacity(target.srcs.len());
    let mut referenced = Vec::new();
    let mut order = Vec::with_capacity(target.srcs.len());
    for entry in std::mem::take(&mut target.srcs) {
        if let Some(id) = referenced_target(root, target, &entry, ids, loading)? {
            order.push(source_ref(&id));
            referenced.push(id);
        } else {
            order.push(AttrValue::String(entry.clone()));
            kept.push(entry);
        }
    }
    target.typed_attrs.remove(SOURCES_ORDER_ATTR);
    if !kept.is_empty() && !referenced.is_empty() {
        target
            .typed_attrs
            .insert(SOURCES_ORDER_ATTR.to_string(), AttrValue::List(order));
    }
    target.srcs = kept;
    add_edges(target, SOURCES_ROLE, referenced);
    Ok(())
}

pub(crate) fn link_attribute_roles(target: &mut Target, schema: &TargetKindSchema) {
    for role in schema.deps.iter().filter(|role| role.attribute) {
        let entries = match target.typed_attrs.get(&role.name) {
            Some(AttrValue::String(entry)) => vec![entry.clone()],
            Some(AttrValue::List(values)) => values
                .iter()
                .filter_map(AttrValue::as_str)
                .map(ToOwned::to_owned)
                .collect(),
            // A select or another shape stays for validation to report.
            _ => continue,
        };
        let referenced = entries
            .iter()
            .filter(|entry| !entry.is_empty())
            .filter_map(|entry| crate::normalize_manifest_target(&target.package, entry).ok())
            .collect();
        add_edges(target, &role.name, referenced);
    }
}

/// Fill each role that declares `default_verb` and has no entries
/// with the package's targets that have that verb, then keep the
/// entries a role's `label_filter` allows.
fn select_role_targets(targets: &mut [Target], schemas: &HashMap<&str, &TargetKindSchema>) {
    let mut plans = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let Some(schema) = schemas.get(target.kind.as_str()) else {
            continue;
        };
        for role in &schema.deps {
            if role.default_verb.is_none() && role.label_filter.is_none() {
                continue;
            }
            let entries = target
                .dependency_edges
                .get(&role.name)
                .cloned()
                .unwrap_or_default();
            let lookup = |id: &str| Ok(targets.iter().find(|other| other.id() == id).cloned());
            if let Ok(entries) = select_entries(target, role, entries, targets, schemas, lookup) {
                plans.push((index, role.name.clone(), entries));
            }
        }
    }
    for (index, role, entries) in plans {
        let edges = &mut targets[index].dependency_edges;
        if entries.is_empty() {
            edges.remove(&role);
        } else {
            edges.insert(role, entries);
        }
    }
}

/// The target ids `role` of `target` holds: `entries`, or, when they and the
/// role's attribute are empty and the role declares `default_verb`,
/// every other target of the package in `candidates` with that verb
/// and no `manual` label. A role with `label_filter` then keeps the entries
/// whose labels match, and every entry whose kind forwards. `lookup` finds a
/// listed target, which may be in another package.
fn select_entries(
    target: &Target,
    role: &crate::DepSchema,
    mut entries: Vec<String>,
    candidates: &[Target],
    schemas: &HashMap<&str, &TargetKindSchema>,
    mut lookup: impl FnMut(&str) -> Result<Option<Target>>,
) -> Result<Vec<String>> {
    if entries.is_empty() && attribute_is_empty(target, &role.name) {
        if let Some(verb) = &role.default_verb {
            let id = target.id();
            entries = candidates
                .iter()
                .filter(|other| {
                    other.package == target.package
                        && other.id() != id
                        && schemas.get(other.kind.as_str()).is_some_and(|schema| {
                            schema.verbs.iter().any(|declared| declared.name == *verb)
                                && schema.attrs.iter().all(|attr| {
                                    attr.enables_verb.as_ref() != Some(verb)
                                        || attr.enabled(&other.typed_attrs)
                                })
                        })
                        && !labels(other).iter().any(|label| label == "manual")
                })
                .map(Target::id)
                .collect();
        }
    }
    let Some(filters) = role
        .label_filter
        .as_deref()
        .and_then(|name| target.typed_attrs.get(name))
        .map(string_list)
    else {
        return Ok(entries);
    };
    let mut kept = Vec::with_capacity(entries.len());
    for id in entries {
        let keep = lookup(&id)?.is_none_or(|listed| {
            if forwarding_role(schemas, &listed.kind).is_some() {
                return true;
            }
            let mut tags = labels(&listed);
            let size = schemas.get(listed.kind.as_str()).and_then(|schema| {
                let attr = schema
                    .attrs
                    .iter()
                    .find(|attr| attr.name == "size" && attr.ty == "string")?;
                listed
                    .typed_attrs
                    .get("size")
                    .and_then(AttrValue::as_str)
                    .or(attr.default.as_deref())
            });
            if let Some(size) = size {
                tags.push(size.to_owned());
            }
            labels_match(&tags, &filters)
        });
        if keep {
            kept.push(id);
        }
    }
    Ok(kept)
}

fn attribute_is_empty(target: &Target, name: &str) -> bool {
    match target.typed_attrs.get(name) {
        None => true,
        Some(AttrValue::List(values)) => values.is_empty(),
        Some(_) => false,
    }
}

fn string_list(value: &AttrValue) -> Vec<String> {
    match value {
        AttrValue::List(values) => values
            .iter()
            .filter_map(AttrValue::as_str)
            .map(ToOwned::to_owned)
            .collect(),
        AttrValue::String(value) => vec![value.clone()],
        _ => Vec::new(),
    }
}

/// The labels a target declares for test discovery.
fn labels(target: &Target) -> Vec<String> {
    target
        .typed_attrs
        .get("labels")
        .map_or_else(Vec::new, string_list)
}

/// Whether `labels` hold every positive filter and no negative one. A filter
/// starting with `-` is negative; a leading `+` only marks a positive one.
fn labels_match(labels: &[String], filters: &[String]) -> bool {
    filters.iter().all(|filter| {
        if let Some(excluded) = filter.strip_prefix('-') {
            !labels.iter().any(|label| label == excluded)
        } else {
            let required = filter.strip_prefix('+').unwrap_or(filter);
            labels.iter().any(|label| label == required)
        }
    })
}

fn add_edges(target: &mut Target, role: &str, referenced: Vec<String>) {
    if referenced.is_empty() {
        return;
    }
    let edges = target.dependency_edges.entry(role.to_string()).or_default();
    for id in referenced {
        if !edges.contains(&id) {
            edges.push(id);
        }
    }
}

/// The forwarding role of `kind`, when its schema declares one.
fn forwarding_role<'a>(
    schemas: &HashMap<&str, &'a TargetKindSchema>,
    kind: &str,
) -> Option<&'a str> {
    schemas
        .get(kind)?
        .deps
        .iter()
        .find(|role| role.forwards)
        .map(|role| role.name.as_str())
}

fn forward_dependencies(
    targets: &mut [Target],
    schemas: &HashMap<&str, &TargetKindSchema>,
) -> Result<()> {
    let forwarding = targets
        .iter()
        .filter_map(|target| {
            let role = forwarding_role(schemas, &target.kind)?;
            Some((
                target.id(),
                target
                    .dependency_edges
                    .get(role)
                    .cloned()
                    .unwrap_or_default(),
            ))
        })
        .collect::<HashMap<_, _>>();
    if forwarding.is_empty() {
        return Ok(());
    }
    let mut resolved = HashMap::new();
    for id in forwarding.keys() {
        let mut stack = Vec::new();
        let targets = resolve_forwarding(id, &forwarding, &mut stack)?;
        resolved.insert(id.clone(), targets);
    }
    let forward = |ids: &mut Vec<String>| {
        if !ids.iter().any(|id| resolved.contains_key(id)) {
            return;
        }
        let mut seen = BTreeSet::new();
        *ids = std::mem::take(ids)
            .into_iter()
            .flat_map(|id| resolved.get(&id).cloned().unwrap_or_else(|| vec![id]))
            .filter(|id| seen.insert(id.clone()))
            .collect();
    };
    for target in targets.iter_mut() {
        forward(&mut target.deps);
        for edges in target.dependency_edges.values_mut() {
            forward(edges);
        }
        if let Some(AttrValue::List(order)) = target.typed_attrs.get_mut(SOURCES_ORDER_ATTR) {
            *order = std::mem::take(order)
                .into_iter()
                .flat_map(|entry| {
                    let id = match &entry {
                        AttrValue::Map(map) => map.get("target").and_then(AttrValue::as_str),
                        _ => None,
                    };
                    match id.and_then(|id| resolved.get(id)) {
                        Some(ids) => ids.iter().map(|id| source_ref(id)).collect(),
                        None => vec![entry],
                    }
                })
                .collect();
        }
    }
    Ok(())
}

fn resolve_forwarding(
    id: &str,
    forwarding: &HashMap<String, Vec<String>>,
    stack: &mut Vec<String>,
) -> Result<Vec<String>> {
    let Some(next) = forwarding.get(id) else {
        return Ok(vec![id.to_string()]);
    };
    if stack.iter().any(|seen| seen == id) || stack.len() > MAX_FORWARDING_DEPTH {
        stack.push(id.to_string());
        return Err(Error::Eval {
            path: id.to_string(),
            message: format!(
                "targets forward to each other in a cycle: {}; point one of them at a target that builds",
                stack.join(" -> ")
            ),
        });
    }
    stack.push(id.to_string());
    let mut out = Vec::new();
    for target in next {
        for resolved in resolve_forwarding(target, forwarding, stack)? {
            if !out.contains(&resolved) {
                out.push(resolved);
            }
        }
    }
    stack.pop();
    Ok(out)
}

/// The targets selecting `id` on the command line stands for: `id` itself, or
/// what it forwards to when its kind declares a forwarding role. Only the
/// manifests of the packages involved are read.
/// The targets `ids` stand for in a loaded graph: each id itself, or for a
/// target whose kind forwards, such as a `test_suite` a resolver emitted, the
/// targets it forwards to, recursively.
#[must_use]
pub fn forwarded_in_graph(
    graph: &[crate::GraphTarget],
    schemas: &[TargetKindSchema],
    ids: &[String],
) -> Vec<String> {
    let schemas = schemas
        .iter()
        .map(|schema| (schema.kind.as_str(), schema))
        .collect::<HashMap<_, _>>();
    let by_id = graph
        .iter()
        .map(|target| (target.label.id.as_str(), target))
        .collect::<HashMap<_, _>>();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = ids.iter().rev().cloned().collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let forwarded = by_id.get(id.as_str()).and_then(|target| {
            let role = forwarding_role(&schemas, &target.kind)?;
            Some(
                target
                    .dependency_edges
                    .get(role)
                    .cloned()
                    .unwrap_or_default(),
            )
        });
        match forwarded {
            Some(targets) => pending.extend(targets.into_iter().rev()),
            None => out.push(id),
        }
    }
    out
}

pub fn forwarded_selection(root: &Path, id: &str) -> Result<Vec<String>> {
    let configuration = crate::load_workspace_configuration(root)?;
    let manifests = crate::starlark_manifest::read_manifests_unrecorded(root)?.unwrap_or_default();
    let mut schemas = None;
    let mut stack = Vec::new();
    let package = |package: &str| load_package(root, &manifests, package, &configuration);
    forwarded_selection_from(root, id, &package, &mut schemas, &mut stack)
}

fn forwarded_selection_from(
    root: &Path,
    id: &str,
    load_package: &dyn Fn(&str) -> Result<Vec<Target>>,
    schemas: &mut Option<Vec<TargetKindSchema>>,
    stack: &mut Vec<String>,
) -> Result<Vec<String>> {
    let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
    let display = crate::STARLARK_BUILD_FILE_NAME.to_string();
    let package_targets = load_package(package)?;
    let Some(target) = package_targets.iter().find(|target| target.name == name) else {
        return Ok(vec![id.to_string()]);
    };
    if schemas.is_none() {
        *schemas = Some(crate::target_kind_schemas_for_workspace(root)?);
    }
    let Some(role) = schemas
        .as_ref()
        .and_then(|schemas| schemas.iter().find(|schema| schema.kind == target.kind))
        .and_then(|schema| schema.deps.iter().find(|role| role.forwards))
        .cloned()
    else {
        return Ok(vec![id.to_string()]);
    };
    let mut raw = target
        .dependency_edges
        .get(&role.name)
        .cloned()
        .unwrap_or_default();
    if role.attribute {
        raw.extend(
            target
                .typed_attrs
                .get(&role.name)
                .map_or_else(Vec::new, string_list),
        );
    }
    let mut entries = Vec::with_capacity(raw.len());
    for entry in raw {
        entries.push(
            crate::normalize_manifest_target(package, &entry).map_err(|source| {
                Error::DepReference {
                    path: display.clone(),
                    target: name.to_string(),
                    source,
                }
            })?,
        );
    }
    let kinds = schemas.as_ref().map_or_else(HashMap::new, |schemas| {
        schemas
            .iter()
            .map(|schema| (schema.kind.as_str(), schema))
            .collect::<HashMap<_, _>>()
    });
    let selected = select_entries(target, &role, entries, &package_targets, &kinds, |id| {
        let (listed_package, listed_name) = id.rsplit_once('/').unwrap_or(("", id));
        Ok(load_package(listed_package)?
            .into_iter()
            .find(|listed| listed.name == listed_name))
    })?;
    drop(kinds);
    if stack.iter().any(|seen| seen == id) || stack.len() > MAX_FORWARDING_DEPTH {
        stack.push(id.to_string());
        return Err(Error::Eval {
            path: display,
            message: format!(
                "targets forward to each other in a cycle: {}; point one of them at a target that builds",
                stack.join(" -> ")
            ),
        });
    }
    stack.push(id.to_string());
    let mut out = Vec::new();
    for next in selected {
        for resolved in forwarded_selection_from(root, &next, load_package, schemas, stack)? {
            if !out.contains(&resolved) {
                out.push(resolved);
            }
        }
    }
    stack.pop();
    Ok(out)
}

/// The targets the root manifest declares in `package`.
fn load_package(
    root: &Path,
    manifests: &crate::starlark_manifest::Manifests,
    package: &str,
    configuration: &crate::BuildConfiguration,
) -> Result<Vec<Target>> {
    let Some(source) = manifests.get(package) else {
        return Ok(Vec::new());
    };
    crate::manifest::load_toml_with_configuration(
        crate::STARLARK_BUILD_FILE_NAME,
        source,
        root,
        package,
        configuration,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_entries_are_never_target_references() {
        assert_eq!(entry_target_id("app", "./gen"), Some("app/gen".into()));
        assert_eq!(entry_target_id("app", "gen"), Some("app/gen".into()));
        assert_eq!(entry_target_id("", "gen"), Some("gen".into()));
        assert_eq!(
            entry_target_id("app", "../tools/gen"),
            Some("tools/gen".into())
        );
        assert_eq!(
            entry_target_id("app", "tools/gen"),
            Some("tools/gen".into())
        );
        assert_eq!(entry_target_id("app", "src/*.c"), None);
        assert_eq!(entry_target_id("app", "gen?.c"), None);
        assert_eq!(entry_target_id("app", "[ab].c"), None);
    }

    /// Writes `files`. One at `<package>/struo.star` holds the TOML document
    /// that the root `struo.star` declares for the package.
    fn workspace(files: &[(&str, &str)]) -> tempfile::TempDir {
        let tmp = tempfile::TempDir::new().unwrap();
        let manifest = tmp.path().join(crate::STARLARK_BUILD_FILE_NAME);
        let mut declared = String::new();
        for (path, contents) in files {
            if let Some(package) = path.strip_suffix("/struo.star") {
                crate::starlark_manifest::write_declaring(tmp.path(), package, contents);
                declared.push_str(&std::fs::read_to_string(&manifest).unwrap());
                continue;
            }
            let path = tmp.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
        std::fs::write(manifest, declared).unwrap();
        tmp
    }

    fn codes(root: &Path) -> Vec<(String, Option<String>)> {
        crate::validate_workspace(root)
            .unwrap()
            .into_iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.target))
            .collect()
    }

    const GENERATOR: &str = r#"[[target]]
name = "gen"
kind = "genrule"
[target.attrs]
outs = ["gen.h"]
cmd = "echo > $@"
"#;

    #[test]
    fn a_target_in_srcs_becomes_a_srcs_dependency() {
        let tmp = workspace(&[
            ("tools/struo.star", GENERATOR),
            (
                "app/struo.star",
                "[[target]]\nname = \"lib\"\nkind = \"c_library\"\nsrcs = [\"src/*.c\", \"../tools/gen\"]\n",
            ),
            ("app/src/a.c", ""),
        ]);
        let graph = crate::load_graph_workspace(tmp.path()).unwrap();
        let lib = graph.iter().find(|t| t.label.id == "app/lib").unwrap();
        assert_eq!(lib.srcs, vec!["src/*.c"]);
        assert_eq!(lib.dependency_edges[SOURCES_ROLE], vec!["tools/gen"]);
        assert!(codes(tmp.path()).is_empty(), "{:?}", codes(tmp.path()));
    }

    #[test]
    fn a_name_that_is_both_a_file_and_a_target_is_ambiguous() {
        let tmp = workspace(&[
            (
                "app/struo.star",
                &format!(
                    "{GENERATOR}\n[[target]]\nname = \"lib\"\nkind = \"c_library\"\nsrcs = [\"./gen\"]\n"
                ),
            ),
            ("app/gen", ""),
        ]);
        let diagnostics = crate::validate_workspace(tmp.path()).unwrap();
        let ambiguous = diagnostics
            .iter()
            .find(|d| d.code == "ambiguous_source")
            .expect("ambiguous_source");
        assert_eq!(ambiguous.target.as_deref(), Some("app/lib"));
        assert_eq!(ambiguous.attribute.as_deref(), Some("srcs"));
        assert_eq!(ambiguous.repairs.len(), 2);
    }

    #[test]
    fn a_kind_without_a_srcs_role_rejects_a_target_in_srcs() {
        let tmp = workspace(&[(
            "app/struo.star",
            &format!(
                "{GENERATOR}\n[[target]]\nname = \"k\"\nkind = \"kotlin_jvm_library\"\nsrcs = [\"./gen\"]\n"
            ),
        )]);
        let graph = crate::load_graph_workspace(tmp.path()).unwrap();
        let kotlin = graph.iter().find(|t| t.label.id == "app/k").unwrap();
        let diagnostic = kotlin
            .diagnostics
            .iter()
            .find(|d| d.code == "unsupported_source_target")
            .expect("unsupported_source_target on the graph target");
        assert!(diagnostic
            .repairs
            .iter()
            .any(|repair| repair.contains("`c_library`")));
    }

    #[test]
    fn a_missing_literal_source_lists_nearby_targets() {
        let tmp = workspace(&[(
            "app/struo.star",
            &format!("{GENERATOR}\n[[target]]\nname = \"lib\"\nkind = \"c_library\"\nsrcs = [\"./gne\"]\n"),
        )]);
        let diagnostics = crate::validate_workspace(tmp.path()).unwrap();
        let missing = diagnostics
            .iter()
            .find(|d| d.code == "missing_source")
            .unwrap();
        assert!(
            missing
                .repairs
                .iter()
                .any(|repair| repair.contains("./gen")),
            "{missing:?}"
        );
    }

    #[test]
    fn test_suites_default_to_the_package_tests_and_filter_listed_tests_by_label() {
        let test = |name: &str, labels: &str| {
            format!("[[target]]\nname = \"{name}\"\nkind = \"rust_test\"\nsrcs = [\"{name}.rs\"]\n[target.attrs]\ncrate_root = \"{name}.rs\"\nlabels = {labels}\n\n")
        };
        let suite = |name: &str, attrs: &str| {
            format!(
                "[[target]]\nname = \"{name}\"\nkind = \"test_suite\"\n[target.attrs]\n{attrs}\n\n"
            )
        };
        let manifest = [
            test("small", "[]\nsize = \"small\""),
            test("flaky", r#"["small", "flaky"]"#),
            test("large", r#"["large"]"#),
            test("manual", r#"["manual", "small"]"#),
            suite("all", ""),
            suite("default_size", r#"tags = ["medium"]"#),
            suite("stable", r#"tags = ["small", "-flaky"]"#),
            suite(
                "listed",
                "tests = [\"./large\", \"./manual\", \"./all\"]\ntags = [\"+small\"]",
            ),
        ]
        .concat();
        let tmp = workspace(&[("app/struo.star", &manifest)]);
        let graph = crate::load_graph_workspace(tmp.path()).unwrap();
        let tests = |suite: &str| {
            let target = graph.iter().find(|t| t.label.id == suite).unwrap();
            target
                .dependency_edges
                .get("tests")
                .cloned()
                .unwrap_or_default()
        };
        // An empty `tests` takes every test of the package except `manual`.
        assert_eq!(tests("app/all"), ["app/small", "app/flaky", "app/large"]);
        assert_eq!(tests("app/stable"), ["app/small"]);
        assert_eq!(tests("app/default_size"), ["app/flaky", "app/large"]);
        // The filter skips `large` but keeps the explicitly listed `manual`
        // test, and leaves the tests of the nested suite unfiltered.
        assert_eq!(
            tests("app/listed"),
            ["app/manual", "app/small", "app/flaky", "app/large"]
        );
        for suite in ["app/all", "app/stable", "app/listed", "app/default_size"] {
            assert_eq!(
                forwarded_selection(tmp.path(), suite).unwrap(),
                tests(suite),
                "{suite}"
            );
        }
    }

    #[test]
    fn dependents_of_an_alias_depend_on_its_actual_target() {
        let tmp = workspace(&[(
            "app/struo.star",
            &format!(
                "{GENERATOR}\n[[target]]\nname = \"g\"\nkind = \"alias\"\n[target.attrs]\nactual = \"./gen\"\n\n[[target]]\nname = \"lib\"\nkind = \"c_library\"\nsrcs = [\"./g\"]\n"
            ),
        )]);
        let graph = crate::load_graph_workspace(tmp.path()).unwrap();
        let lib = graph.iter().find(|t| t.label.id == "app/lib").unwrap();
        assert_eq!(lib.dependency_edges[SOURCES_ROLE], vec!["app/gen"]);
        assert_eq!(
            forwarded_selection(tmp.path(), "app/g").unwrap(),
            vec!["app/gen"]
        );
        assert!(codes(tmp.path()).is_empty(), "{:?}", codes(tmp.path()));
    }

    fn role(name: &str, inherits: bool) -> crate::DepSchema {
        crate::DepSchema {
            name: name.into(),
            expected_providers: Vec::new(),
            docs: String::new(),
            min_count: 0,
            max_count: None,
            waits: true,
            attribute: false,
            forwards: false,
            inherits,
            host: false,
            default_verb: None,
            label_filter: None,
        }
    }

    fn kind(name: &str, deps: Vec<crate::DepSchema>) -> TargetKindSchema {
        TargetKindSchema {
            kind: name.into(),
            docs: String::new(),
            attrs: Vec::new(),
            has_resolver: false,
            resolver_metadata_only: false,
            lock: None,
            lock_per_target: false,
            lock_name_fold: None,
            has_impl: false,
            accepts_ready_dependencies: false,
            deps,
            providers: Vec::new(),
            verbs: Vec::new(),
            tools: Vec::new(),
            source_references: Vec::new(),
            examples: Vec::new(),
        }
    }

    fn target(name: &str, kind: &str, deps: &[&str], edges: &[(&str, &[&str])]) -> Target {
        Target {
            package: "pkg".into(),
            kind: kind.into(),
            name: name.into(),
            deps: deps.iter().map(|dep| (*dep).to_string()).collect(),
            dependency_edges: edges
                .iter()
                .map(|(role, ids)| {
                    (
                        (*role).to_string(),
                        ids.iter().map(|id| (*id).to_string()).collect(),
                    )
                })
                .collect(),
            srcs: Vec::new(),
            visibility: Vec::new(),
            unmet_compatibility: Vec::new(),
            exec_properties: std::collections::BTreeMap::new(),
            attrs: std::collections::BTreeMap::new(),
            typed_attrs: std::collections::BTreeMap::new(),
            resolver_input_exclude: Vec::new(),
            generated_by: None,
        }
    }

    #[test]
    fn inheriting_roles_add_the_named_targets_dependencies_first() {
        let schemas = [
            kind(
                "lib",
                vec![
                    role("deps", false),
                    role("macros", false),
                    role("tools", false),
                ],
            ),
            kind(
                "test",
                vec![
                    role("deps", false),
                    role("macros", false),
                    role("crate", true),
                ],
            ),
        ];
        let schemas = schemas
            .iter()
            .map(|schema| (schema.kind.as_str(), schema))
            .collect::<HashMap<_, _>>();
        let mut targets = vec![
            target(
                "lib",
                "lib",
                &["pkg/a", "pkg/b", "pkg/t"],
                &[("macros", &["pkg/m"]), ("tools", &["pkg/tool"])],
            ),
            target(
                "t",
                "test",
                &["pkg/b", "pkg/c", "pkg/lib"],
                &[("crate", &["pkg/lib"])],
            ),
        ];
        inherit_dependencies(&mut targets, &schemas);
        let test = &targets[1];
        assert_eq!(test.deps, vec!["pkg/a", "pkg/b", "pkg/c", "pkg/lib"]);
        assert_eq!(test.dependency_edges["macros"], vec!["pkg/m"]);
        assert_eq!(test.dependency_edges["crate"], vec!["pkg/lib"]);
        assert!(!test.dependency_edges.contains_key("tools"));
        assert_eq!(targets[0].deps, vec!["pkg/a", "pkg/b", "pkg/t"]);
    }

    #[test]
    fn forwarding_cycles_are_reported() {
        let forwarding = HashMap::from([
            ("a".to_string(), vec!["b".to_string()]),
            ("b".to_string(), vec!["a".to_string()]),
        ]);
        let error = resolve_forwarding("a", &forwarding, &mut Vec::new())
            .unwrap_err()
            .to_string();
        assert!(error.contains("a -> b -> a"), "{error}");
    }

    #[test]
    fn forwarding_flattens_chains_and_keeps_order() {
        let forwarding = HashMap::from([
            (
                "suite".to_string(),
                vec!["inner".to_string(), "c".to_string()],
            ),
            (
                "inner".to_string(),
                vec!["alias".to_string(), "b".to_string()],
            ),
            ("alias".to_string(), vec!["a".to_string()]),
        ]);
        assert_eq!(
            resolve_forwarding("suite", &forwarding, &mut Vec::new()).unwrap(),
            vec!["a", "b", "c"]
        );
    }
}
