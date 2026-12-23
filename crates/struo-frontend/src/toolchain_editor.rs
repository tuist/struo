//! Edits the toolchain instances that the root `struo.star` declares.
//!
//! The editor writes fields as given and validates the result with the same
//! rules that load the manifest. It knows nothing about any family: what a
//! family's `select` fields or components mean belongs to its target kind.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table};

use crate::graph::Diagnostic;

/// One change to a toolchain instance. Fields left unset keep their value.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolchainEdit {
    pub instance: String,
    /// Remove the instance instead of editing it.
    #[serde(default)]
    pub remove: bool,
    pub family: Option<String>,
    /// Replaces the whole `select` table.
    pub select: Option<BTreeMap<String, serde_json::Value>>,
    pub platforms: Option<Vec<String>>,
    /// `Some([])` writes an empty list; use `clear_components` to fall back
    /// to the family's defaults.
    pub components: Option<Vec<String>>,
    #[serde(default)]
    pub clear_components: bool,
    pub facts: Option<String>,
    pub default: Option<bool>,
}

/// Apply `edit` to `toml_src` and return the new manifest body.
///
/// # Errors
///
/// Returns diagnostics when the manifest does not parse, the edit is
/// contradictory, or the resulting instances fail validation. The input is
/// never partially modified.
pub fn apply_toolchain_edit(
    toml_src: &str,
    edit: &ToolchainEdit,
) -> Result<String, Vec<Diagnostic>> {
    let name = edit.instance.as_str();
    let diagnostic = |code: &str, message: String| {
        Diagnostic::new(code, message).with_target(format!("toolchains.{name}"))
    };
    let mut doc: DocumentMut = toml_src.parse().map_err(|err: toml_edit::TomlError| {
        vec![Diagnostic::new(
            "toml_parse_error",
            format!("could not parse `struo.star`: {err}"),
        )]
    })?;
    if !doc.contains_key("toolchains") {
        let mut table = Table::new();
        table.set_implicit(true);
        doc.insert("toolchains", Item::Table(table));
    }
    let toolchains = doc["toolchains"].as_table_mut().ok_or_else(|| {
        vec![
            Diagnostic::new("toolchains_invalid", "`toolchains` must be a table")
                .with_repair("declare each instance with `toolchain(...)`"),
        ]
    })?;

    if edit.remove {
        let other_fields = edit.family.is_some()
            || edit.select.is_some()
            || edit.platforms.is_some()
            || edit.components.is_some()
            || edit.clear_components
            || edit.facts.is_some()
            || edit.default.is_some();
        if other_fields {
            return Err(vec![diagnostic(
                "toolchain_edit_conflict",
                "`remove` cannot be combined with field changes".into(),
            )]);
        }
        if toolchains.remove(name).is_none() {
            return Err(vec![diagnostic(
                "toolchain_not_found",
                format!("no `toolchain(name = \"{name}\")` to remove"),
            )]);
        }
        return validated(&doc);
    }
    if edit.clear_components && edit.components.is_some() {
        return Err(vec![diagnostic(
            "toolchain_edit_conflict",
            "`components` and `clear_components` cannot both be set".into(),
        )
        .with_attribute("components")]);
    }

    let entry = toolchains
        .entry(name)
        .or_insert_with(|| Item::Table(Table::new()));
    let table = entry.as_table_mut().ok_or_else(|| {
        vec![diagnostic(
            "toolchain_invalid",
            format!("`toolchains.{name}` must be a table"),
        )]
    })?;
    if let Some(family) = &edit.family {
        table["family"] = value(family.as_str());
    }
    if let Some(select) = &edit.select {
        let mut inline = InlineTable::new();
        for (key, field) in select {
            let toml = json_to_toml(field).ok_or_else(|| {
                vec![diagnostic(
                    "toolchain_select_invalid",
                    format!(
                        "select field `{key}` must be a string, number, boolean or list of them"
                    ),
                )
                .with_attribute("select")]
            })?;
            inline.insert(key, toml);
        }
        table["select"] = value(inline);
    }
    if let Some(platforms) = &edit.platforms {
        table["platforms"] = value(string_array(platforms));
    }
    if let Some(components) = &edit.components {
        table["components"] = value(string_array(components));
    }
    if edit.clear_components {
        table.remove("components");
    }
    if let Some(facts) = &edit.facts {
        table["facts"] = value(facts.as_str());
    }
    match edit.default {
        Some(true) => table["default"] = value(true),
        Some(false) => {
            table.remove("default");
        }
        None => {}
    }
    validated(&doc)
}

fn validated(doc: &DocumentMut) -> Result<String, Vec<Diagnostic>> {
    let out = doc.to_string();
    crate::load_toolchains_toml_str(crate::STARLARK_BUILD_FILE_NAME, &out).map_err(|error| {
        vec![Diagnostic::new("toolchain_invalid", error.to_string()).with_repair(
            "set `family` and a workspace-relative `facts` path, and mark at most one instance per family with default = true",
        )]
    })?;
    Ok(out)
}

fn string_array(items: &[String]) -> Array {
    items.iter().map(String::as_str).collect()
}

fn json_to_toml(field: &serde_json::Value) -> Option<toml_edit::Value> {
    Some(match field {
        serde_json::Value::String(text) => text.as_str().into(),
        serde_json::Value::Bool(flag) => (*flag).into(),
        serde_json::Value::Number(number) => match number.as_i64() {
            Some(integer) => integer.into(),
            None => number.as_f64()?.into(),
        },
        serde_json::Value::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(json_to_toml(item)?);
            }
            array.into()
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(instance: &str) -> ToolchainEdit {
        ToolchainEdit {
            instance: instance.into(),
            ..ToolchainEdit::default()
        }
    }

    #[test]
    fn adds_edits_and_removes_instances_preserving_other_content() {
        let source = "# keep me\n[local_cache]\nmax_size = \"1GB\"\n";
        let added = apply_toolchain_edit(
            source,
            &ToolchainEdit {
                family: Some("example-compiler".into()),
                select: Some(BTreeMap::from([("version".into(), "12.4".into())])),
                platforms: Some(vec!["linux-x86_64".into()]),
                facts: Some("toolchains/compiler-12.facts.json".into()),
                default: Some(true),
                ..edit("compiler-12")
            },
        )
        .unwrap();
        assert!(added.starts_with(source), "{added}");
        let instances = crate::load_toolchains_toml_str("struo.star", &added).unwrap();
        assert_eq!(instances[0].family, "example-compiler");
        assert!(instances[0].default);

        let edited = apply_toolchain_edit(
            &added,
            &ToolchainEdit {
                components: Some(vec!["runtime".into()]),
                default: Some(false),
                ..edit("compiler-12")
            },
        )
        .unwrap();
        let instances = crate::load_toolchains_toml_str("struo.star", &edited).unwrap();
        assert_eq!(
            instances[0].components.as_deref(),
            Some(&["runtime".to_string()][..])
        );
        assert!(!instances[0].default);
        assert_eq!(instances[0].select["version"], "12.4");

        let removed = apply_toolchain_edit(
            &edited,
            &ToolchainEdit {
                remove: true,
                ..edit("compiler-12")
            },
        )
        .unwrap();
        assert!(crate::load_toolchains_toml_str("struo.star", &removed)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn rejects_edits_that_leave_invalid_instances() {
        let missing_facts = apply_toolchain_edit(
            "",
            &ToolchainEdit {
                family: Some("example-compiler".into()),
                ..edit("compiler-12")
            },
        )
        .unwrap_err();
        assert_eq!(missing_facts[0].code, "toolchain_invalid");
        let escaping = apply_toolchain_edit(
            "",
            &ToolchainEdit {
                family: Some("example-compiler".into()),
                facts: Some("../outside.json".into()),
                ..edit("compiler-12")
            },
        )
        .unwrap_err();
        assert!(
            escaping[0].message.contains("workspace-relative"),
            "{escaping:?}"
        );
        let absent = apply_toolchain_edit(
            "",
            &ToolchainEdit {
                remove: true,
                ..edit("compiler-12")
            },
        )
        .unwrap_err();
        assert_eq!(absent[0].code, "toolchain_not_found");
    }
}
