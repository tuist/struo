//! Schema-only validation for a single `[[target]]` table.
//!
//! Given a [`TargetSpec`] (the shape the editor produces) and the
//! workspace's target kind registry, [`validate_target`] returns a list of
//! [`Diagnostic`]s. An empty list means the target shape matches the
//! target kind's declared contract. The check is local: it does not resolve
//! dep references or read other manifests.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value as JsonValue;

use crate::graph::{AttrSchema, Diagnostic, GraphTarget, TargetKindSchema};
use crate::manifest_editor::TargetSpec;
use crate::target::AttrValue;
use crate::target_ref::validate_target_name;

trait AttrLike: Sized {
    fn type_name(&self) -> &'static str;
    fn as_str(&self) -> Option<&str>;
    fn is_bool(&self) -> bool;
    fn is_i64(&self) -> bool;
    fn is_f64(&self) -> bool;
    fn as_list(&self) -> Option<&[Self]>;
    fn for_each_map_entry(
        &self,
        f: &mut dyn FnMut(&str, &Self) -> Result<(), String>,
    ) -> Option<Result<(), String>>;
    fn select_branches(&self) -> Option<Vec<(&str, &Self)>>;
    fn concat_parts(&self) -> Option<&[Self]>;
}

impl AttrLike for JsonValue {
    fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "bool",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) => "array",
            Self::Object(_) => "table",
        }
    }

    fn as_str(&self) -> Option<&str> {
        Self::as_str(self)
    }

    fn is_bool(&self) -> bool {
        Self::is_boolean(self)
    }

    fn is_i64(&self) -> bool {
        matches!(self, Self::Number(n) if n.is_i64())
    }

    fn is_f64(&self) -> bool {
        matches!(self, Self::Number(n) if n.is_f64())
    }

    fn as_list(&self) -> Option<&[Self]> {
        Self::as_array(self).map(Vec::as_slice)
    }

    fn for_each_map_entry(
        &self,
        f: &mut dyn FnMut(&str, &Self) -> Result<(), String>,
    ) -> Option<Result<(), String>> {
        let Self::Object(entries) = self else {
            return None;
        };
        for (key, value) in entries {
            if let Err(err) = f(key, value) {
                return Some(Err(err));
            }
        }
        Some(Ok(()))
    }

    fn select_branches(&self) -> Option<Vec<(&str, &Self)>> {
        let Self::Object(map) = self else {
            return None;
        };
        if map.len() != 1 {
            return None;
        }
        let Self::Object(branches) = map.get("select")? else {
            return None;
        };
        Some(branches.iter().map(|(k, v)| (k.as_str(), v)).collect())
    }

    fn concat_parts(&self) -> Option<&[Self]> {
        match self {
            Self::Object(map) if map.len() == 1 => map.get("concat")?.as_array().map(Vec::as_slice),
            _ => None,
        }
    }
}

impl AttrLike for AttrValue {
    fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Integer(_) => "number",
            Self::Float(v) if v.is_finite() => "number",
            Self::Float(_) => "null",
            Self::String(_) => "string",
            Self::List(_) => "array",
            Self::Map(_) => "table",
        }
    }

    fn as_str(&self) -> Option<&str> {
        Self::as_str(self)
    }

    fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    fn is_i64(&self) -> bool {
        matches!(self, Self::Integer(_))
    }

    fn is_f64(&self) -> bool {
        matches!(self, Self::Integer(_)) || matches!(self, Self::Float(v) if v.is_finite())
    }

    fn as_list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    fn for_each_map_entry(
        &self,
        f: &mut dyn FnMut(&str, &Self) -> Result<(), String>,
    ) -> Option<Result<(), String>> {
        let Self::Map(entries) = self else {
            return None;
        };
        for (key, value) in entries {
            if let Err(err) = f(key, value) {
                return Some(Err(err));
            }
        }
        Some(Ok(()))
    }

    fn select_branches(&self) -> Option<Vec<(&str, &Self)>> {
        let Self::Map(map) = self else {
            return None;
        };
        if map.len() != 1 {
            return None;
        }
        let Self::Map(branches) = map.get("select")? else {
            return None;
        };
        Some(branches.iter().map(|(k, v)| (k.as_str(), v)).collect())
    }

    fn concat_parts(&self) -> Option<&[Self]> {
        match self {
            Self::Map(map) if map.len() == 1 => match map.get("concat")? {
                Self::List(parts) => Some(parts.as_slice()),
                _ => None,
            },
            _ => None,
        }
    }
}

struct TargetView<'a> {
    name: &'a str,
    target_id: &'a str,
    kind: &'a str,
    deps_len: usize,
    dependencies: &'a BTreeMap<String, Vec<String>>,
    visibility: &'a [String],
}

/// Validate `target` against `schemas`. Returns an empty `Vec` if the
/// target's shape is acceptable to its target kind.
#[must_use]
pub fn validate_target(target: &TargetSpec, schemas: &[TargetKindSchema]) -> Vec<Diagnostic> {
    let view = TargetView {
        name: &target.name,
        target_id: &target.name,
        kind: &target.kind,
        deps_len: target.deps.len(),
        dependencies: &target.dependencies,
        visibility: &target.visibility,
    };
    let schema = schemas.iter().find(|s| s.kind == target.kind);
    let mut diagnostics = Vec::new();
    validate_target_view(
        &view,
        schema,
        schemas,
        target.attrs.iter().map(|(k, v)| (k.as_str(), v)),
        |name| target.attrs.contains_key(name),
        &mut diagnostics,
    );
    diagnostics
}

/// Validate a loaded [`GraphTarget`] directly without cloning it into a
/// [`TargetSpec`] or serializing its attributes to JSON.
pub(crate) fn validate_graph_target(
    target: &GraphTarget,
    schema_index: &HashMap<&str, &TargetKindSchema>,
    schemas: &[TargetKindSchema],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let start = diagnostics.len();
    let schema = schema_index.get(target.kind.as_str()).copied();
    validate_target_view(
        &graph_target_view(target),
        schema,
        schemas,
        target.attrs.iter().map(|(k, v)| (k.as_str(), v)),
        |name| target.attrs.contains_key(name),
        diagnostics,
    );
    for diagnostic in &mut diagnostics[start..] {
        if diagnostic.target.is_none() {
            diagnostic.target = Some(target.label.id.clone());
        }
    }
}

fn graph_target_view(target: &GraphTarget) -> TargetView<'_> {
    TargetView {
        name: &target.label.name,
        target_id: &target.label.id,
        kind: &target.kind,
        deps_len: target.deps.len(),
        dependencies: &target.dependency_edges,
        visibility: &target.visibility,
    }
}

/// Validate the attributes `target` sets, but not the ones it leaves out, nor
/// a value whose declared type is unknown: only the target kind can fix that.
pub(crate) fn validate_graph_attrs(
    target: &GraphTarget,
    schema: &TargetKindSchema,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let attrs = target
        .attrs
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .filter(|(name, _)| {
            let declared = schema.attrs.iter().find(|attr| attr.name == *name);
            declared.is_none_or(|attr| is_known_type(&attr.ty))
        });
    validate_attrs(&graph_target_view(target), schema, attrs, diagnostics);
}

fn is_known_type(ty: &str) -> bool {
    let ty = ty.trim();
    if let Some(inner) = strip_wrapper(ty, "list<") {
        return is_known_type(inner);
    }
    if let Some(inner) = strip_wrapper(ty, "map<") {
        return split_map_params(inner)
            .is_ok_and(|(key, value)| key == "string" && is_known_type(value));
    }
    matches!(
        ty,
        "any"
            | "string"
            | "target"
            | "package_relative_path"
            | "bool"
            | "int"
            | "integer"
            | "float"
    )
}

fn validate_attrs<'a, V: AttrLike + 'a>(
    target: &TargetView<'_>,
    schema: &TargetKindSchema,
    attrs: impl Iterator<Item = (&'a str, &'a V)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (attr_name, attr_value) in attrs {
        if let Some(attr_schema) = declared_attr(target.target_id, attr_name, schema, diagnostics) {
            validate_attr(target, attr_name, attr_value, attr_schema, diagnostics);
        }
    }
}

fn validate_target_view<'a, V: AttrLike + 'a>(
    target: &TargetView<'_>,
    schema: Option<&TargetKindSchema>,
    schemas: &[TargetKindSchema],
    attrs: impl Iterator<Item = (&'a str, &'a V)>,
    has_attr: impl Fn(&str) -> bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !validate_target_identity(target, diagnostics) {
        return;
    }
    validate_target_visibility(target, diagnostics);

    let Some(schema) = schema else {
        diagnostics.push(
            Diagnostic::new(
                "unknown_target_kind",
                format!("target kind `{}` is not registered", target.kind),
            )
            .with_target(target.target_id)
            .with_attribute("kind")
            .with_repair(suggest_known_kinds(target.kind, schemas)),
        );
        return;
    };

    validate_dependency_roles(target, schema, diagnostics);
    validate_dependency_counts(target, schema, diagnostics);
    validate_required_attrs(target.target_id, &has_attr, schema, diagnostics);
    validate_attrs(target, schema, attrs, diagnostics);
}

fn declared_attr<'a>(
    target_id: &str,
    name: &str,
    schema: &'a TargetKindSchema,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<&'a AttrSchema> {
    if name == crate::SOURCES_ORDER_ATTR || name == crate::COMPATIBILITY_REPAIR_ATTR {
        return None;
    }
    let attr = schema.attrs.iter().find(|a| a.name == name);
    if attr.is_none() {
        diagnostics.push(
            Diagnostic::new(
                "unknown_attr",
                format!(
                    "target kind `{}` does not declare attribute `{name}`",
                    schema.kind
                ),
            )
            .with_target(target_id)
            .with_attribute(name)
            .with_repair(suggest_known_attrs(name, schema)),
        );
    }
    attr
}

fn validate_target_identity(target: &TargetView<'_>, diagnostics: &mut Vec<Diagnostic>) -> bool {
    if target.name.trim().is_empty() {
        diagnostics.push(
            Diagnostic::new("target_name_required", "target `name` must not be empty")
                .with_attribute("name"),
        );
    } else if let Err(err) = validate_target_name(target.name) {
        diagnostics.push(
            Diagnostic::new("invalid_target_name", err.to_string())
                .with_target(target.target_id)
                .with_attribute("name"),
        );
    }

    if target.kind.trim().is_empty() {
        diagnostics.push(
            Diagnostic::new("target_kind_required", "target `kind` must not be empty")
                .with_target(target.target_id)
                .with_attribute("kind"),
        );
        return false;
    }
    true
}

fn validate_target_visibility(target: &TargetView<'_>, diagnostics: &mut Vec<Diagnostic>) {
    for entry in target.visibility {
        if crate::workspace_validator::visibility_entry_is_valid("", entry) {
            continue;
        }
        diagnostics.push(
            Diagnostic::new(
                "invalid_visibility",
                format!("target `{}` has invalid visibility entry `{entry}`", target.name),
            )
            .with_target(target.target_id)
            .with_attribute("visibility")
            .with_repair(
                "Use `public`, `private`, an exact target such as `tools/Generator`, a package entry such as `package:apps`, or a subtree entry such as `subtree:apps`",
            ),
        );
    }
}

fn validate_dependency_roles(
    target: &TargetView<'_>,
    schema: &TargetKindSchema,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for role in target.dependencies.keys() {
        // Workspace validation explains a `srcs` role the kind does not
        // declare, with the kinds that do.
        if role == crate::SOURCES_ROLE && !schema.deps.iter().any(|edge| &edge.name == role) {
            continue;
        }
        if role == "deps" || !schema.deps.iter().any(|edge| &edge.name == role) {
            diagnostics.push(
                Diagnostic::new(
                    "unknown_dependency_role",
                    format!(
                        "target kind `{}` does not declare dependency role `{role}`",
                        schema.kind
                    ),
                )
                .with_target(target.target_id)
                .with_attribute(format!("dependencies.{role}"))
                .with_repair(suggest_known_dependency_roles(schema)),
            );
        }
    }
}

fn validate_dependency_counts(
    target: &TargetView<'_>,
    schema: &TargetKindSchema,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for edge in &schema.deps {
        let count = if edge.name == "deps" {
            target.deps_len
        } else {
            target.dependencies.get(&edge.name).map_or(0, Vec::len)
        };
        if count >= edge.min_count && edge.max_count.is_none_or(|maximum| count <= maximum) {
            continue;
        }
        let attribute = if edge.name == "deps" {
            "deps".to_string()
        } else {
            format!("dependencies.{}", edge.name)
        };
        let expected = dependency_count_expectation(edge.min_count, edge.max_count);
        diagnostics.push(
            Diagnostic::new(
                "dependency_count_mismatch",
                format!(
                    "dependency role `{}` must contain {expected}; got {count}",
                    edge.name
                ),
            )
            .with_target(target.target_id)
            .with_attribute(&attribute)
            .with_repair(format!("Set `target.{attribute}` to contain {expected}")),
        );
    }
}

fn dependency_count_expectation(minimum: usize, maximum: Option<usize>) -> String {
    match maximum {
        Some(maximum) if minimum == maximum => {
            format!("exactly {minimum} {}", dependency_unit(minimum))
        }
        Some(maximum) if minimum == 0 => {
            format!("at most {maximum} {}", dependency_unit(maximum))
        }
        Some(maximum) => format!("between {minimum} and {maximum} dependencies"),
        None => format!("at least {minimum} {}", dependency_unit(minimum)),
    }
}

fn dependency_unit(count: usize) -> &'static str {
    if count == 1 {
        "dependency"
    } else {
        "dependencies"
    }
}

pub(crate) fn validate_required_attrs(
    target_id: &str,
    has_attr: &dyn Fn(&str) -> bool,
    schema: &TargetKindSchema,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for attr_schema in &schema.attrs {
        if !attr_schema.required && attr_schema.required_unless.is_none() {
            continue;
        }
        if has_attr(&attr_schema.name) {
            continue;
        }
        if let Some(other) = &attr_schema.required_unless {
            if !has_attr(other) {
                diagnostics.push(
                    Diagnostic::new(
                        "missing_required_attr",
                        format!(
                            "target kind `{}` requires `{}` or `{other}`",
                            schema.kind, attr_schema.name
                        ),
                    )
                    .with_target(target_id)
                    .with_attribute(attr_schema.name.as_str())
                    .with_repair(format!("Set `{}` or `{other}`", attr_schema.name)),
                );
            }
        } else if attr_schema.required {
            diagnostics.push(
                Diagnostic::new(
                    "missing_required_attr",
                    format!(
                        "target kind `{}` requires attribute `{}`",
                        schema.kind, attr_schema.name
                    ),
                )
                .with_target(target_id)
                .with_attribute(attr_schema.name.as_str())
                .with_repair(format!(
                    "Set `target.attrs.{}` to a value of type `{}`",
                    attr_schema.name, attr_schema.ty
                )),
            );
        }
    }
}

fn suggest_known_dependency_roles(schema: &TargetKindSchema) -> String {
    let roles = schema
        .deps
        .iter()
        .map(|edge| edge.name.as_str())
        .filter(|name| *name != "deps")
        .collect::<Vec<_>>();
    if roles.is_empty() {
        return "Remove the named dependency role; this target kind declares none".to_string();
    }
    format!("Use one of: {}", roles.join(", "))
}

fn validate_attr<V: AttrLike>(
    target: &TargetView<'_>,
    attr_name: &str,
    attr_value: &V,
    attr_schema: &AttrSchema,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !attr_schema.implemented {
        diagnostics.push(
            Diagnostic::new(
                "unimplemented_attr",
                format!(
                    "target kind `{}` declares attribute `{attr_name}` for discovery, but does not implement it yet",
                    target.kind
                ),
            )
            .with_target(target.target_id)
            .with_attribute(attr_name)
            .with_repair(format!(
                "Remove `target.attrs.{attr_name}` until the target kind implements it"
            )),
        );
        return;
    }
    if let Some(parts) = attr_value.concat_parts() {
        for part in parts {
            match part.select_branches() {
                Some(branches) => {
                    validate_select_attr(target, attr_name, attr_schema, &branches, diagnostics);
                }
                None => {
                    validate_attr_value(target, attr_name, part, attr_schema, None, diagnostics);
                }
            }
        }
    } else if let Some(branches) = attr_value.select_branches() {
        validate_select_attr(target, attr_name, attr_schema, &branches, diagnostics);
    } else {
        validate_attr_value(
            target,
            attr_name,
            attr_value,
            attr_schema,
            None,
            diagnostics,
        );
    }
}

fn validate_select_attr<V: AttrLike>(
    target: &TargetView<'_>,
    attr_name: &str,
    attr_schema: &AttrSchema,
    branches: &[(&str, &V)],
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !attr_schema.configurable {
        diagnostics.push(
            Diagnostic::new(
                "select_on_non_configurable_attr",
                format!("attribute `{attr_name}` is not configurable but uses `select()`"),
            )
            .with_target(target.target_id)
            .with_attribute(attr_name)
            .with_repair(format!(
                "Replace the select value with one `{}` value",
                attr_schema.ty
            )),
        );
        return;
    }
    for &(branch, branch_value) in branches {
        validate_attr_value(
            target,
            attr_name,
            branch_value,
            attr_schema,
            Some(branch),
            diagnostics,
        );
    }
}

fn validate_attr_value<V: AttrLike>(
    target: &TargetView<'_>,
    attr_name: &str,
    value: &V,
    attr_schema: &AttrSchema,
    select_branch: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Err(err) = check_type(value, &attr_schema.ty) {
        let detail = select_branch
            .map(|branch| format!("select branch `{branch}`: {err}"))
            .unwrap_or(err);
        diagnostics.push(type_mismatch(target, attr_name, &attr_schema.ty, &detail));
        return;
    }
    let Some(value) = value.as_str() else {
        return;
    };
    if !attr_schema.allowed_values.is_empty()
        && !attr_schema
            .allowed_values
            .iter()
            .any(|allowed| allowed == value)
    {
        let location =
            select_branch.map_or_default(|branch| format!(" in select branch `{branch}`"));
        diagnostics.push(
            Diagnostic::new(
                "attr_value_not_allowed",
                format!(
                    "attribute `{attr_name}`{location} must be one of: {}; got `{value}`",
                    attr_schema.allowed_values.join(", ")
                ),
            )
            .with_target(target.target_id)
            .with_attribute(attr_name)
            .with_repair(format!(
                "Set `target.attrs.{attr_name}` to one of: {}",
                attr_schema.allowed_values.join(", ")
            )),
        );
        return;
    }
    if attr_schema
        .disallowed_values
        .iter()
        .any(|disallowed| disallowed == value.trim())
    {
        let location =
            select_branch.map_or_default(|branch| format!(" in select branch `{branch}`"));
        diagnostics.push(
            Diagnostic::new(
                "attr_value_disallowed",
                format!(
                    "attribute `{attr_name}`{location} must not be {}; got `{value}`",
                    describe_disallowed_values(&attr_schema.disallowed_values)
                ),
            )
            .with_target(target.target_id)
            .with_attribute(attr_name)
            .with_repair(format!(
                "Set `target.attrs.{attr_name}` to a value other than {}",
                describe_disallowed_values(&attr_schema.disallowed_values)
            )),
        );
    }
}

fn describe_disallowed_values(values: &[String]) -> String {
    values
        .iter()
        .map(|value| {
            if value.is_empty() {
                "empty".to_string()
            } else {
                format!("`{value}`")
            }
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn type_mismatch(target: &TargetView<'_>, attr_name: &str, ty: &str, err: &str) -> Diagnostic {
    Diagnostic::new(
        "attr_type_mismatch",
        format!("attribute `{attr_name}` expects type `{ty}`: {err}"),
    )
    .with_target(target.target_id)
    .with_attribute(attr_name)
    .with_repair(format!(
        "Set `target.attrs.{attr_name}` to a value of type `{ty}`"
    ))
}

fn check_type<V: AttrLike>(value: &V, ty: &str) -> Result<(), String> {
    let ty = ty.trim();
    if let Some(inner) = strip_wrapper(ty, "list<") {
        let Some(items) = value.as_list() else {
            return Err(format!("expected an array, got {}", value.type_name()));
        };
        for (index, item) in items.iter().enumerate() {
            check_type(item, inner).map_err(|err| format!("element [{index}]: {err}"))?;
        }
        return Ok(());
    }
    if let Some(inner) = strip_wrapper(ty, "map<") {
        if value.type_name() != "table" {
            return Err(format!("expected a table, got {}", value.type_name()));
        }
        let (key_ty, value_ty) = split_map_params(inner)?;
        if key_ty != "string" {
            return Err(format!(
                "map key type `{key_ty}` is not supported; TOML keys are always strings",
            ));
        }
        return value
            .for_each_map_entry(&mut |key, sub| {
                check_type(sub, value_ty).map_err(|err| format!("entry `{key}`: {err}"))
            })
            .unwrap_or(Ok(()));
    }
    match ty {
        "any" => Ok(()),
        "string" | "target" => {
            if value.as_str().is_some() {
                Ok(())
            } else {
                Err(format!("expected a string, got {}", value.type_name()))
            }
        }
        "package_relative_path" => match value.as_str() {
            Some(path)
                if !path.contains(['\\', ':', '\0'])
                    && path.split('/').all(|part| !matches!(part, "" | "." | "..")) =>
            {
                Ok(())
            }
            _ => {
                Err("expected a literal package-relative path without `.` or `..` segments".into())
            }
        },
        "bool" => {
            if value.is_bool() {
                Ok(())
            } else {
                Err(format!("expected a bool, got {}", value.type_name()))
            }
        }
        "int" | "integer" => {
            if value.is_i64() {
                Ok(())
            } else {
                Err(format!("expected an integer, got {}", value.type_name()))
            }
        }
        "float" => {
            if value.is_f64() {
                Ok(())
            } else {
                Err(format!(
                    "expected a floating-point number, got {}",
                    value.type_name()
                ))
            }
        }
        other => Err(format!(
            "unknown attribute type `{other}` declared by target kind schema"
        )),
    }
}

fn strip_wrapper<'a>(ty: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = ty.strip_prefix(prefix)?;
    rest.strip_suffix('>')
}

fn split_map_params(inner: &str) -> Result<(&str, &str), String> {
    let mut parts = inner.splitn(2, ',');
    let key = parts
        .next()
        .ok_or_else(|| "missing map key type".to_string())?
        .trim();
    let value = parts
        .next()
        .ok_or_else(|| format!("map type `map<{inner}>` is missing the value type"))?
        .trim();
    Ok((key, value))
}

fn suggest_known_kinds(kind: &str, schemas: &[TargetKindSchema]) -> String {
    let kinds: Vec<&str> = schemas.iter().map(|s| s.kind.as_str()).collect();
    if let Some(nearest) = crate::nearest_name(kind, kinds.iter().copied()) {
        return format!("Change `kind` to `{nearest}`");
    }
    format!("known target kinds: {}", kinds.join(", "))
}

fn suggest_known_attrs(attr: &str, schema: &TargetKindSchema) -> String {
    if schema.attrs.is_empty() {
        return format!("target kind `{}` declares no attributes", schema.kind);
    }
    let names: Vec<&str> = schema
        .attrs
        .iter()
        .map(|a: &AttrSchema| a.name.as_str())
        .collect();
    if let Some(nearest) = crate::nearest_name(attr, names.iter().copied()) {
        return format!("Rename `{attr}` to `{nearest}`");
    }
    format!(
        "attributes declared by target kind `{}`: {}",
        schema.kind,
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::built_in_target_kind_schemas;
    use serde_json::json;
    use serde_json::Map as JsonMap;

    fn schema_named(kind: &str) -> TargetKindSchema {
        built_in_target_kind_schemas()
            .into_iter()
            .find(|s| s.kind == kind)
            .expect("target kind exists")
    }

    #[test]
    fn unimplemented_attributes_fail_static_validation() {
        let mut target = target("Library", "rust_library");
        target
            .attrs
            .insert("doc_deps".to_string(), json!(["DocumentationOnly"]));

        let diagnostics = validate_target(&target, &built_in_target_kind_schemas());
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "unimplemented_attr")
            .expect("unimplemented attribute diagnostic");

        assert_eq!(diagnostic.attribute.as_deref(), Some("doc_deps"));
        assert!(diagnostic.repairs[0].contains("Remove"));
        assert!(schema_named("rust_library")
            .attrs
            .iter()
            .find(|attr| attr.name == "doc_deps")
            .is_some_and(|attr| !attr.implemented));
    }

    fn target(name: &str, kind: &str) -> TargetSpec {
        TargetSpec {
            name: name.to_string(),
            kind: kind.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn missing_required_attr_produces_diagnostic_with_attribute_scope() {
        let schemas = vec![schema_named("apple_library")];
        // apple_library requires `platform`.
        let target = target("Hello", "apple_library");
        let diagnostics = validate_target(&target, &schemas);
        let missing = diagnostics
            .iter()
            .find(|d| {
                d.code == "missing_required_attr" && d.attribute.as_deref() == Some("platform")
            })
            .expect("missing platform diagnostic");
        assert_eq!(missing.target.as_deref(), Some("Hello"));
        assert!(missing.repairs[0].contains("target.attrs.platform"));
        assert!(missing.repairs[0].contains("string"));
    }

    #[test]
    fn unknown_kind_produces_diagnostic_with_repair() {
        let schemas = built_in_target_kind_schemas();
        let target = target("Hello", "mystery_kind");
        let diagnostics = validate_target(&target, &schemas);
        let unknown = diagnostics
            .iter()
            .find(|d| d.code == "unknown_target_kind")
            .expect("unknown_target_kind diagnostic");
        assert!(!unknown.repairs.is_empty());
        assert!(unknown.repairs[0].contains("apple_library"));
    }

    #[test]
    fn unknown_attr_lists_known_attrs_as_repair() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        t.attrs.insert("wat".to_string(), json!("nope"));
        let diagnostics = validate_target(&t, &schemas);
        let unknown = diagnostics
            .iter()
            .find(|d| d.code == "unknown_attr" && d.attribute.as_deref() == Some("wat"))
            .expect("unknown wat diagnostic");
        assert!(unknown.repairs[0].contains("platform"));
    }

    #[test]
    fn named_dependency_roles_validate_against_the_selected_kind() {
        let schemas = built_in_target_kind_schemas();
        let mut valid = target("Library", "rust_library");
        valid
            .dependencies
            .insert("proc_macro_deps".to_string(), vec!["./derive".to_string()]);
        assert!(validate_target(&valid, &schemas).is_empty());

        valid
            .dependencies
            .insert("compiler_plugins".to_string(), vec!["./plugin".to_string()]);
        let diagnostics = validate_target(&valid, &schemas);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "unknown_dependency_role")
            .expect("unknown dependency role diagnostic");
        assert_eq!(
            diagnostic.attribute.as_deref(),
            Some("dependencies.compiler_plugins")
        );
        assert!(diagnostic.repairs[0].contains("proc_macro_deps"));
        assert!(diagnostic.repairs[0].contains("link_deps"));
    }

    #[test]
    fn dependency_count_reports_structured_diagnostic() {
        let schemas = vec![schema_named("apple_thinned_package")];
        for deps in [
            Vec::new(),
            vec!["./App".to_string(), "./OtherApp".to_string()],
        ] {
            let mut target = target("AppThinned", "apple_thinned_package");
            target.deps = deps;
            target
                .attrs
                .insert("device_model".to_string(), json!("iPhone17,1"));

            let diagnostics = validate_target(&target, &schemas);
            let diagnostic = diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == "dependency_count_mismatch")
                .expect("dependency count diagnostic");

            assert_eq!(diagnostic.target.as_deref(), Some("AppThinned"));
            assert_eq!(diagnostic.attribute.as_deref(), Some("deps"));
            assert!(diagnostic.message.contains("exactly 1 dependency"));
            assert!(diagnostic.repairs[0].contains("target.deps"));
        }
    }

    #[test]
    fn type_mismatch_diagnoses_with_scope() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        // platform should be a string; pass a number.
        t.attrs.insert("platform".to_string(), json!(42));
        let diagnostics = validate_target(&t, &schemas);
        let mismatch = diagnostics
            .iter()
            .find(|d| d.code == "attr_type_mismatch" && d.attribute.as_deref() == Some("platform"))
            .expect("mismatch diagnostic");
        assert!(mismatch.message.contains("string"));
        assert!(mismatch.message.contains("number"));
        assert!(mismatch.repairs[0].contains("target.attrs.platform"));
        assert!(mismatch.repairs[0].contains("string"));
    }

    #[test]
    fn list_of_strings_validates_each_element() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        // sdk_frameworks is list<string>. Pass a list with one bad entry.
        t.attrs
            .insert("sdk_frameworks".to_string(), json!(["UIKit", 42]));
        let diagnostics = validate_target(&t, &schemas);
        let mismatch = diagnostics
            .iter()
            .find(|d| d.attribute.as_deref() == Some("sdk_frameworks"))
            .expect("mismatch diagnostic");
        assert!(mismatch.message.contains("element [1]"));
    }

    #[test]
    fn map_validates_value_type() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_application");
        t.attrs.insert("platform".to_string(), json!("ios"));
        t.attrs
            .insert("bundle_id".to_string(), json!("dev.struo.X"));
        // info_plist_substitutions is map<string,string>. Pass a bool value.
        let mut subs = JsonMap::new();
        subs.insert("KEY".to_string(), json!(true));
        t.attrs.insert(
            "info_plist_substitutions".to_string(),
            JsonValue::Object(subs),
        );
        let diagnostics = validate_target(&t, &schemas);
        let mismatch = diagnostics
            .iter()
            .find(|d| d.attribute.as_deref() == Some("info_plist_substitutions"))
            .expect("mismatch diagnostic");
        assert!(mismatch.message.contains("entry `KEY`"));
    }

    #[test]
    fn configurable_select_validates_each_branch_value() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        t.attrs.insert(
            "sdk_frameworks".to_string(),
            json!({ "select": { "ios": ["UIKit"], "default": [] } }),
        );
        let diagnostics = validate_target(&t, &schemas);
        assert!(
            diagnostics.is_empty(),
            "expected select value to validate, got {diagnostics:?}"
        );
    }

    #[test]
    fn configurable_select_reports_branch_type_mismatch() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        t.attrs.insert(
            "sdk_frameworks".to_string(),
            json!({ "select": { "ios": "UIKit" } }),
        );
        let diagnostics = validate_target(&t, &schemas);
        let mismatch = diagnostics
            .iter()
            .find(|d| d.code == "attr_type_mismatch")
            .expect("branch mismatch diagnostic");
        assert!(mismatch.message.contains("select branch `ios`"));
    }

    #[test]
    fn constrained_string_value_reports_structured_diagnostic() {
        let mut schema = schema_named("react_native_bundle");
        schema
            .attrs
            .iter_mut()
            .find(|attr| attr.name == "platform")
            .unwrap()
            .allowed_values = vec!["ios".to_string(), "android".to_string()];
        let schemas = vec![schema];
        let mut target = target("Bundle", "react_native_bundle");
        target.attrs.insert("platform".to_string(), json!("web"));

        let diagnostics = validate_target(&target, &schemas);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "attr_value_not_allowed")
            .expect("allowed-value diagnostic");

        assert_eq!(diagnostic.target.as_deref(), Some("Bundle"));
        assert_eq!(diagnostic.attribute.as_deref(), Some("platform"));
        assert!(diagnostic.message.contains("ios, android"));
        assert!(diagnostic.repairs[0].contains("target.attrs.platform"));
    }

    #[test]
    fn disallowed_string_value_reports_structured_diagnostic() {
        let schemas = vec![schema_named("apple_thinned_package")];
        for value in ["", "  ", "all", " all "] {
            let mut target = target("AppThinned", "apple_thinned_package");
            target
                .attrs
                .insert("device_model".to_string(), json!(value));

            let diagnostics = validate_target(&target, &schemas);
            let diagnostic = diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == "attr_value_disallowed")
                .expect("disallowed-value diagnostic");

            assert_eq!(diagnostic.target.as_deref(), Some("AppThinned"));
            assert_eq!(diagnostic.attribute.as_deref(), Some("device_model"));
            assert!(diagnostic.message.contains("empty or `all`"));
            assert!(diagnostic.repairs[0].contains("target.attrs.device_model"));
        }
    }

    #[test]
    fn select_on_non_configurable_attr_reports_specific_code() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert(
            "platform".to_string(),
            json!({ "select": { "default": "ios" } }),
        );
        let diagnostics = validate_target(&t, &schemas);
        let diagnostic = diagnostics
            .iter()
            .find(|d| d.code == "select_on_non_configurable_attr")
            .expect("non-configurable select diagnostic");
        assert_eq!(diagnostic.attribute.as_deref(), Some("platform"));
        assert!(!diagnostic.repairs.is_empty());
    }

    #[test]
    fn float_types_match_the_public_module_contract() {
        assert!(check_type(&json!(1.5), "float").is_ok());
        assert!(check_type(&json!([1.5, 2.5]), "list<float>").is_ok());
        assert!(check_type(&json!({ "ratio": 1.5 }), "map<string,float>").is_ok());
        assert!(check_type(&json!(1), "float").is_err());
    }

    #[test]
    fn valid_minimal_apple_library_returns_no_diagnostics() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("Hello", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        let diagnostics = validate_target(&t, &schemas);
        assert!(
            diagnostics.is_empty(),
            "expected no diagnostics, got: {diagnostics:?}",
        );
    }

    #[test]
    fn empty_name_diagnoses_with_attribute_scope_only() {
        let schemas = built_in_target_kind_schemas();
        let mut t = target("", "apple_library");
        t.attrs.insert("platform".to_string(), json!("ios"));
        let diagnostics = validate_target(&t, &schemas);
        let name_diag = diagnostics
            .iter()
            .find(|d| d.code == "target_name_required")
            .expect("name diagnostic");
        assert_eq!(name_diag.attribute.as_deref(), Some("name"));
        assert!(name_diag.target.is_none());
    }
}
