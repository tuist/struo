//! Renders manifest documents as the Starlark calls that evaluate to them.

use std::fmt::Write;

use super::environment::{is_reserved, TARGET_FIELDS};

const KEYWORDS: [&str; 33] = [
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "load", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// A target's keyword arguments: its fields first, then each attribute,
/// with attributes that cannot be keywords collected into `attrs`.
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

pub(super) fn call(function: &str, arguments: &[(String, String)]) -> String {
    let mut text = format!("{function}(\n");
    for (key, value) in arguments {
        let _ = writeln!(text, "    {key} = {value},");
    }
    text.push_str(")\n");
    text
}

/// `text` with every line `depth` levels deeper. Rendered strings escape
/// their newlines, so no line starts inside one.
pub(super) fn indent(text: &str, depth: usize) -> String {
    let prefix = "    ".repeat(depth);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                "\n".to_owned()
            } else {
                format!("{prefix}{line}\n")
            }
        })
        .collect()
}

/// A function that declares `body`, and the `directory(...)` call that runs it
/// for `package`.
pub(super) fn directory_block(source: &str, package: &str, body: &str) -> String {
    let name = identifier(source, package);
    format!(
        "def {name}():\n{}\ndirectory({}, {name})\n",
        indent(body.trim_matches('\n'), 1),
        string(package)
    )
}

/// A function name for `package` that `source` does not use yet.
pub(super) fn identifier(source: &str, package: &str) -> String {
    let mut name = package
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();
    let taken = |name: &str| {
        !is_identifier(name)
            || is_reserved(name)
            || crate::modules::built_in_target_kind_names().any(|kind| kind == name)
            || source
                .split(|c: char| !(c == '_' || c.is_ascii_alphanumeric()))
                .any(|word| word == name)
    };
    while taken(&name) {
        name = if name.starts_with(|c: char| c.is_ascii_digit()) {
            format!("_{name}")
        } else {
            format!("{name}_targets")
        };
    }
    name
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

pub(super) fn string(text: &str) -> String {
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
