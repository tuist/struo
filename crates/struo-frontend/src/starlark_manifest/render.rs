//! Renders `struo.toml` documents as the `struo.star` files that evaluate
//! to them, so starters can be handed out in either format.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use super::environment::{is_reserved, FLAG_DECLARERS, ROOT_SETTINGS, TARGET_FIELDS};
use super::{exported_kinds, parse};
use crate::error::{Error, Result};
use crate::graph::TargetKindExampleFile;
use crate::{STARLARK_BUILD_FILE_NAME, TOML_BUILD_FILE_NAME};

const KEYWORDS: [&str; 33] = [
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "load", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// Replaces every `struo.toml` in an example bundle with the `struo.star`
/// that declares the same targets and settings. Kinds defined by `.star`
/// files in the bundle are loaded from them.
pub fn convert_example_manifests_to_starlark(files: &mut [TargetKindExampleFile]) -> Result<()> {
    let mut defined = BTreeMap::new();
    for file in files.iter().filter(|file| {
        file.contents_base64.is_none()
            && Path::new(&file.path)
                .extension()
                .is_some_and(|extension| extension == "star")
    }) {
        for (symbol, kind) in exported_kinds(&parse(&file.path, file.contents.clone())?) {
            defined.insert(kind, (file.path.clone(), symbol));
        }
    }
    for file in files.iter_mut() {
        let path = Path::new(&file.path);
        if path.file_name().and_then(|name| name.to_str()) != Some(TOML_BUILD_FILE_NAME) {
            continue;
        }
        let directory = path
            .parent()
            .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());
        let fail = |message: String| Error::Eval {
            path: file.path.clone(),
            message,
        };
        let document: toml::Table =
            toml::from_str(&file.contents).map_err(|error| fail(error.to_string()))?;
        file.contents = render(&document, &directory, &defined).map_err(fail)?;
        file.path = if directory.is_empty() {
            STARLARK_BUILD_FILE_NAME.to_owned()
        } else {
            format!("{directory}/{STARLARK_BUILD_FILE_NAME}")
        };
    }
    Ok(())
}

fn render(
    document: &toml::Table,
    directory: &str,
    defined: &BTreeMap<String, (String, String)>,
) -> std::result::Result<String, String> {
    let mut loads: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut body = String::new();
    if let Some(package) = document.get("package") {
        let fields = package.as_table().ok_or("`package` must be a table")?;
        body.push('\n');
        body.push_str(&call("package", &keyword_arguments(fields)?));
    }
    for (key, value) in document {
        match key.as_str() {
            "package" => {}
            "target" => {
                for target in value.as_array().into_iter().flatten() {
                    let target = target
                        .as_table()
                        .ok_or("every `[[target]]` must be a table")?;
                    let kind = target
                        .get("kind")
                        .and_then(toml::Value::as_str)
                        .ok_or("every target needs a string `kind`")?;
                    let symbol = if let Some((file, symbol)) = defined.get(kind) {
                        let symbols = loads.entry(relative_load(directory, file)).or_default();
                        if !symbols.contains(symbol) {
                            symbols.push(symbol.clone());
                        }
                        symbol.as_str()
                    } else if crate::modules::built_in_target_kind_names().any(|name| name == kind)
                        && is_identifier(kind)
                        && !is_reserved(kind)
                    {
                        kind
                    } else {
                        return Err(format!(
                            "target kind `{kind}` is not built in and no `.star` file beside the manifest defines it"
                        ));
                    };
                    body.push('\n');
                    body.push_str(&call(symbol, &target_arguments(target)?));
                }
            }
            "trigger" => {
                for trigger in value.as_array().into_iter().flatten() {
                    let fields = trigger.as_table().ok_or("every trigger must be a table")?;
                    body.push('\n');
                    body.push_str(&call("trigger", &keyword_arguments(fields)?));
                }
            }
            "flags" => {
                let flags = value.as_table().ok_or("`flags` must be a table")?;
                body.push_str(&flag_calls(flags)?);
            }
            table => {
                let (function, _, keyed) = ROOT_SETTINGS
                    .iter()
                    .find(|(_, name, _)| *name == table)
                    .ok_or_else(|| format!("`{table}` has no struo.star form"))?;
                let fields = value
                    .as_table()
                    .ok_or_else(|| format!("`{table}` must be a table"))?;
                if *keyed {
                    for (name, entry) in fields {
                        let entry = entry
                            .as_table()
                            .ok_or_else(|| format!("`{table}.{name}` must be a table"))?;
                        let mut arguments =
                            vec![("name".to_owned(), literal(&name.as_str().into(), 1))];
                        arguments.extend(keyword_arguments(entry)?);
                        body.push('\n');
                        body.push_str(&call(function, &arguments));
                    }
                } else {
                    body.push('\n');
                    body.push_str(&call(function, &keyword_arguments(fields)?));
                }
            }
        }
    }
    let mut source = String::new();
    for (file, symbols) in &loads {
        let names = symbols
            .iter()
            .map(|symbol| string(symbol))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(source, "load({}, {names})", string(file));
    }
    if loads.is_empty() {
        source.push_str(body.trim_start_matches('\n'));
    } else {
        source.push_str(&body);
    }
    Ok(source)
}

/// One `bool_flag`, `string_flag`, or `int_flag` call per `[flags.<name>]`.
fn flag_calls(flags: &toml::Table) -> std::result::Result<String, String> {
    let mut body = String::new();
    for (name, flag) in flags {
        let flag = flag
            .as_table()
            .ok_or_else(|| format!("`flags.{name}` must be a table"))?;
        let kind = flag.get("type").and_then(toml::Value::as_str);
        let (function, _) = FLAG_DECLARERS
            .iter()
            .find(|(_, declared)| Some(*declared) == kind)
            .ok_or_else(|| {
                format!("`flags.{name}` needs a `type` of `bool`, `string`, or `int`")
            })?;
        let mut arguments = vec![("name".to_owned(), literal(&name.as_str().into(), 1))];
        for (key, field) in flag {
            match key.as_str() {
                "type" => {}
                "default" => {
                    arguments.push(("build_setting_default".to_owned(), literal(field, 1)));
                }
                _ => arguments.push((key.clone(), literal(field, 1))),
            }
        }
        body.push('\n');
        body.push_str(&call(function, &arguments));
    }
    Ok(body)
}

/// A target's keyword arguments: its fields first, then each attribute,
/// with attributes that cannot be keywords collected into `attrs`.
fn target_arguments(target: &toml::Table) -> std::result::Result<Vec<(String, String)>, String> {
    Ok(target_values(target)?
        .into_iter()
        .map(|(key, value)| (key, literal(&value, 1)))
        .collect())
}

/// [`target_arguments`] before rendering each value.
pub(super) fn target_values(
    target: &toml::Table,
) -> std::result::Result<Vec<(String, toml::Value)>, String> {
    let mut arguments = Vec::new();
    for field in ["name"].into_iter().chain(TARGET_FIELDS) {
        if let Some(value) = target.get(field) {
            arguments.push((field.to_owned(), value.clone()));
        }
    }
    let mut explicit = toml::Table::new();
    if let Some(attrs) = target.get("attrs") {
        let attrs = attrs.as_table().ok_or("`attrs` must be a table")?;
        for (key, value) in attrs {
            if is_keyword(key) {
                arguments.push((key.clone(), value.clone()));
            } else {
                explicit.insert(key.clone(), value.clone());
            }
        }
    }
    if !explicit.is_empty() {
        arguments.push(("attrs".to_owned(), toml::Value::Table(explicit)));
    }
    if let Some(key) = target.keys().find(|key| {
        !matches!(key.as_str(), "name" | "kind" | "attrs") && !TARGET_FIELDS.contains(&key.as_str())
    }) {
        return Err(format!("target field `{key}` has no struo.star form"));
    }
    Ok(arguments)
}

/// Whether an attribute can be passed as its own keyword argument.
fn is_keyword(key: &str) -> bool {
    is_identifier(key) && !matches!(key, "name" | "kind" | "attrs") && !TARGET_FIELDS.contains(&key)
}

pub(super) fn keyword_arguments(
    fields: &toml::Table,
) -> std::result::Result<Vec<(String, String)>, String> {
    fields
        .iter()
        .map(|(key, value)| {
            if is_identifier(key) {
                Ok((key.clone(), literal(value, 1)))
            } else {
                Err(format!("`{key}` is not a Starlark keyword argument name"))
            }
        })
        .collect()
}

pub(super) fn call(function: &str, arguments: &[(String, String)]) -> String {
    let mut text = format!("{function}(\n");
    for (key, value) in arguments {
        let _ = writeln!(text, "    {key} = {value},");
    }
    text.push_str(")\n");
    text
}

pub(super) fn literal(value: &toml::Value, depth: usize) -> String {
    let inline = inline_literal(value);
    if inline.len() + depth * 4 <= 88 {
        return inline;
    }
    let indent = "    ".repeat(depth + 1);
    let close = "    ".repeat(depth);
    match value {
        toml::Value::Array(items) => {
            let mut text = "[\n".to_owned();
            for item in items {
                let _ = writeln!(text, "{indent}{},", literal(item, depth + 1));
            }
            text.push_str(&close);
            text.push(']');
            text
        }
        toml::Value::Table(table) => {
            if let Some(branches) = select_branches(table) {
                return format!("select({})", literal(branches, depth));
            }
            if let Some(parts) = concat_parts(table) {
                return parts
                    .iter()
                    .map(|part| literal(part, depth))
                    .collect::<Vec<_>>()
                    .join(" + ");
            }
            let mut text = "{\n".to_owned();
            for (key, item) in table {
                let _ = writeln!(
                    text,
                    "{indent}{}: {},",
                    string(key),
                    literal(item, depth + 1)
                );
            }
            text.push_str(&close);
            text.push('}');
            text
        }
        _ => inline,
    }
}

fn inline_literal(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => string(text),
        toml::Value::Integer(number) => number.to_string(),
        toml::Value::Float(number) => format!("{number:?}"),
        toml::Value::Boolean(true) => "True".to_owned(),
        toml::Value::Boolean(false) => "False".to_owned(),
        toml::Value::Datetime(datetime) => string(&datetime.to_string()),
        toml::Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(inline_literal)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        toml::Value::Table(table) => {
            if let Some(branches) = select_branches(table) {
                return format!("select({})", inline_literal(branches));
            }
            if let Some(parts) = concat_parts(table) {
                return parts
                    .iter()
                    .map(inline_literal)
                    .collect::<Vec<_>>()
                    .join(" + ");
            }
            format!(
                "{{{}}}",
                table
                    .iter()
                    .map(|(key, item)| format!("{}: {}", string(key), inline_literal(item)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// The branches of a `{ select = { ... } }` value, which `select()` writes.
fn select_branches(table: &toml::Table) -> Option<&toml::Value> {
    match (table.len(), table.get("select")) {
        (1, Some(branches @ toml::Value::Table(_))) => Some(branches),
        _ => None,
    }
}

/// The parts of a `{ concat = [...] }` value, which `select() + select()`
/// writes.
fn concat_parts(table: &toml::Table) -> Option<&Vec<toml::Value>> {
    match (table.len(), table.get("concat")) {
        (1, Some(toml::Value::Array(parts))) => Some(parts),
        _ => None,
    }
}

fn string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            control if control.is_control() => {
                let _ = write!(quoted, "\\u{:04x}", u32::from(control));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

pub(super) fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
        && !KEYWORDS.contains(&name)
}

/// The `load()` path from a manifest in `directory` to `file`, both
/// relative to the example root.
fn relative_load(directory: &str, file: &str) -> String {
    let from = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let to = file.split('/').collect::<Vec<_>>();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let ups = from.len() - shared;
    let rest = to[shared..].join("/");
    if ups == 0 {
        format!("./{rest}")
    } else {
        format!("{}{rest}", "../".repeat(ups))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(mut document: toml::Table) -> toml::Table {
        for target in document
            .get_mut("target")
            .and_then(toml::Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let target = target.as_table_mut().unwrap();
            if target
                .get("attrs")
                .and_then(toml::Value::as_table)
                .is_some_and(toml::Table::is_empty)
            {
                target.remove("attrs");
            }
        }
        document
    }

    #[test]
    fn every_built_in_starter_converts_to_struo_star_that_declares_the_same_manifest() {
        let mut converted = 0;
        for schema in crate::built_in_target_kind_schemas_result().unwrap() {
            for example in &schema.examples {
                let bundle = crate::load_example_bundle(example).unwrap();
                let mut files = bundle.files.clone();
                convert_example_manifests_to_starlark(&mut files)
                    .unwrap_or_else(|error| panic!("{}: {error}", example.slug));
                let root = tempfile::tempdir().unwrap();
                for file in &files {
                    let path = root.path().join(&file.path);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, file.decoded_contents().unwrap()).unwrap();
                }
                for original in bundle.files.iter().filter(|file| {
                    Path::new(&file.path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        == Some(TOML_BUILD_FILE_NAME)
                }) {
                    let package = Path::new(&original.path)
                        .parent()
                        .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());
                    let evaluated = super::super::read_manifest_unrecorded(root.path(), &package)
                        .unwrap_or_else(|error| panic!("{} {package}: {error}", example.slug))
                        .unwrap();
                    assert_eq!(
                        normalized(toml::from_str(&evaluated).unwrap()),
                        normalized(toml::from_str(&original.contents).unwrap()),
                        "{} {package}",
                        example.slug
                    );
                    converted += 1;
                }
            }
        }
        assert!(converted > 100, "converted only {converted} manifests");
    }

    #[test]
    fn package_defaults_render_before_every_target() {
        let mut files = vec![TargetKindExampleFile {
            path: "lib/struo.toml".to_owned(),
            contents: "[[target]]\nname = \"a\"\nkind = \"c_library\"\n\n[package]\ndefault_visibility = [\"private\"]\n".to_owned(),
            contents_base64: None,
        }];
        convert_example_manifests_to_starlark(&mut files).unwrap();
        assert_eq!(
            files[0].contents,
            "package(\n    default_visibility = [\"private\"],\n)\n\nc_library(\n    name = \"a\",\n)\n"
        );
    }

    #[test]
    fn renders_selects_custom_kinds_and_attrs_that_cannot_be_keywords() {
        let mut files = vec![
            TargetKindExampleFile {
                path: "defs/kinds.star".to_owned(),
                contents: "stamp = target_kind(kind = \"stamp_file\")\n".to_owned(),
                contents_base64: None,
            },
            TargetKindExampleFile {
                path: "app/struo.toml".to_owned(),
                contents: r#"
[[target]]
name = "app"
kind = "stamp_file"
deps = ["../lib"]
[target.attrs]
name = "renamed"
mode = { select = { release = "fast", default = "slow" } }
"#
                .to_owned(),
                contents_base64: None,
            },
        ];
        convert_example_manifests_to_starlark(&mut files).unwrap();
        assert_eq!(files[1].path, "app/struo.star");
        assert_eq!(
            files[1].contents,
            r#"load("../defs/kinds.star", "stamp")

stamp(
    name = "app",
    deps = ["../lib"],
    mode = select({"default": "slow", "release": "fast"}),
    attrs = {"name": "renamed"},
)
"#
        );
    }
}
