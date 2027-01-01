//! The globals a `struo.star` file evaluates with, and the record they fill.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Component, Path};
use std::sync::LazyLock;

use anyhow::{anyhow, bail, Context};
use starlark::environment::{FrozenModule, Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::none::NoneType;
use starlark::values::{Value, ValueLike};

use super::select::Select;

/// Target fields that a declared document keeps outside `attrs`.
pub(super) const TARGET_FIELDS: [&str; 6] = [
    "srcs",
    "deps",
    "dependencies",
    "visibility",
    "target_compatible_with",
    "exec_properties",
];

/// Root settings, as `function name -> (table, keyed by name)`. Each one
/// writes the table of the same shape.
pub(super) const ROOT_SETTINGS: [(&str, &str, bool); 15] = [
    ("workspace", "workspace", false),
    ("modules", "modules", false),
    ("reporting", "reporting", false),
    ("local_cache", "local_cache", false),
    ("local_execution_state", "local_execution_state", false),
    ("coverage", "coverage", false),
    ("test_selection", "test_selection", false),
    ("use_infrastructure", "infrastructure", false),
    ("cache_provider", "cache_provider", false),
    ("secret_fingerprints", "secret_fingerprints", false),
    ("infrastructure", "infrastructures", true),
    ("toolchain", "toolchains", true),
    ("secret_provider", "secret_providers", true),
    ("config_setting", "config_settings", true),
    ("platform", "platforms", true),
];

/// Flag declarers, as `function name -> flag type`. Each one writes a
/// `[flags.<name>]` table.
pub(super) const FLAG_DECLARERS: [(&str, &str); 3] = [
    ("bool_flag", "bool"),
    ("string_flag", "string"),
    ("int_flag", "int"),
];

/// Explains why `document`, which a `struo.star` declared, is invalid. Names the
/// call and argument to change, because nobody wrote the document itself.
pub(crate) fn invalid_declaration(document: &str, error: &toml::de::Error) -> String {
    let call = error
        .span()
        .and_then(|span| declaring_call(document, span.start));
    match call {
        Some(call) => format!("{call}: {}", error.message()),
        None => error.message().to_owned(),
    }
}

fn declaring_call(document: &str, offset: usize) -> Option<String> {
    let end = document.get(offset..)?.find('\n').unwrap_or(0) + offset;
    let is_header = |line: &&str| line.starts_with('[') && line.ends_with(']');
    let lines = document[..end.max(offset)].lines().collect::<Vec<_>>();
    let header = lines.iter().rposition(&is_header)?;
    let mut path = Vec::new();
    let mut table =
        toml::from_str::<toml::Table>(&format!("[{}]", lines[header].trim_matches(['[', ']'])))
            .ok()?;
    while let Some((key, value)) = std::mem::take(&mut table).into_iter().next() {
        path.push(key);
        if let toml::Value::Table(inner) = value {
            table = inner;
        }
    }
    let field = lines
        .last()
        .filter(|line| !is_header(line))
        .and_then(|line| line.split_once(" = "))
        .map(|(field, _)| field.to_owned());
    let mut path = path.into_iter().chain(field);
    let kind = path.next()?;
    let call = match kind.as_str() {
        "target" => {
            let start = lines.iter().rposition(|line| *line == "[[target]]")?;
            let name = document
                .lines()
                .skip(start + 1)
                .take_while(|line| *line != "[[target]]")
                .find_map(|line| line.strip_prefix("name = \"")?.strip_suffix('"'));
            name.map_or_else(|| "a target".to_owned(), |name| format!("target `{name}`"))
        }
        "trigger" => "`trigger(...)`".to_owned(),
        "flags" => format!("flag `{}`", path.next()?),
        table => match ROOT_SETTINGS.iter().find(|(_, known, _)| *known == table) {
            Some((function, _, true)) => format!("`{function}(name = \"{}\")`", path.next()?),
            Some((function, ..)) => format!("`{function}(...)`"),
            None => return None,
        },
    };
    Some(match path.find(|key| key != "attrs") {
        Some(argument) => format!("`{argument}` in {call}"),
        None => call,
    })
}

const HELPERS: &str = r#"
def select(branches):
    return _struo_select(branches)

def glob(include, exclude = [], exclude_directories = 1, allow_empty = True):
    return _struo_glob(list(include), list(exclude), exclude_directories, allow_empty)

def package(**fields):
    _struo_package(fields)

def package_name():
    return _struo_package_name()

def directory(path, declare, *args, **kwargs):
    previous = _struo_enter(path)
    declare(*args, **kwargs)
    _struo_leave(previous)

def trigger(**fields):
    _struo_trigger(fields)

def bool_flag(**fields):
    _struo_flag("bool", fields)

def string_flag(**fields):
    _struo_flag("string", fields)

def int_flag(**fields):
    _struo_flag("int", fields)
"#;

/// What evaluating the root `struo.star` declared.
#[derive(Default)]
pub(super) struct Record {
    pub(super) root: std::path::PathBuf,
    pub(super) hosted_directories: Option<Vec<String>>,
    /// The directory whose targets are being declared, empty at the root.
    pub(super) package: String,
    /// What each directory declares, by its workspace-relative path.
    pub(super) packages: BTreeMap<String, toml::Table>,
    /// Each `glob(exclude = ...)` expansion, so loading notices files that
    /// start or stop matching.
    pub(super) globs: Vec<Glob>,
    /// Nonzero while a loaded file's top level runs.
    pub(super) loading: usize,
}

impl Record {
    /// What the current directory declared so far.
    pub(super) fn manifest(&mut self) -> &mut toml::Table {
        self.packages.entry(self.package.clone()).or_default()
    }
}

pub(super) struct Glob {
    pub(super) package: String,
    pub(super) include: Vec<String>,
    pub(super) exclude: Vec<String>,
    /// Workspace-relative matches, sorted.
    pub(super) matches: Vec<String>,
}

pub(super) use recorder_type::Recorder;

// The derive emits the unsafe static-type registration Starlark requires.
#[allow(unsafe_code)]
mod recorder_type {
    #[derive(starlark::any::ProvidesStaticType)]
    pub(in super::super) struct Recorder(pub(in super::super) std::cell::RefCell<super::Record>);
}

pub(super) fn recorder<'a>(eval: &Evaluator<'_, 'a, '_>) -> anyhow::Result<&'a Recorder> {
    eval.extra
        .and_then(|extra| extra.downcast_ref::<Recorder>())
        .context("struo.star globals are only available while loading a struo.star file")
}

#[starlark_module]
fn manifest_globals(builder: &mut GlobalsBuilder) {
    fn _struo_target<'v>(
        kind: &str,
        fields: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        if record.loading > 0 {
            bail!("`{kind}(...)` declares a target, so call it from struo.star or from a function it calls, not at the top level of a loaded file");
        }
        let target = target_table(kind, to_toml(fields)?)?;
        record
            .manifest()
            .entry("target")
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .expect("targets are an array")
            .push(toml::Value::Table(target));
        Ok(NoneType)
    }

    fn _struo_setting<'v>(
        function: &str,
        fields: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        let (_, table, keyed) = ROOT_SETTINGS
            .iter()
            .find(|(name, ..)| *name == function)
            .with_context(|| format!("unknown setting `{function}`"))?;
        if !record.package.is_empty() {
            bail!("`{function}(...)` is a workspace setting, so call it at the top level of struo.star, outside directory(...)");
        }
        let toml::Value::Table(mut fields) = to_toml(fields)? else {
            bail!("`{function}(...)` takes keyword arguments");
        };
        if !*keyed {
            if record.manifest().contains_key(*table) {
                bail!("`{function}(...)` is called twice; pass every field in one call");
            }
            record
                .manifest()
                .insert((*table).to_owned(), toml::Value::Table(fields));
            return Ok(NoneType);
        }
        let name = match fields.remove("name") {
            Some(toml::Value::String(name)) if !name.is_empty() => name,
            _ => bail!("`{function}(...)` needs a non-empty `name`"),
        };
        let entries = record
            .manifest()
            .entry(*table)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .expect("keyed settings are a table");
        if entries.contains_key(&name) {
            bail!("`{function}(name = \"{name}\")` is declared twice");
        }
        entries.insert(name, toml::Value::Table(fields));
        Ok(NoneType)
    }

    fn _struo_trigger<'v>(
        fields: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        if !record.package.is_empty() {
            bail!("`trigger(...)` declares a workspace trigger, so call it at the top level of struo.star, outside directory(...)");
        }
        let fields = to_toml(fields)?;
        record
            .manifest()
            .entry("trigger")
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .context("`trigger` is reserved for trigger(...)")?
            .push(fields);
        Ok(NoneType)
    }

    /// `bool_flag`, `string_flag`, or `int_flag`: one `[flags.<name>]` table.
    fn _struo_flag<'v>(
        kind: &str,
        fields: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        let function = format!("{kind}_flag");
        if !record.package.is_empty() {
            bail!("`{function}(...)` declares a workspace flag, so call it at the top level of struo.star, outside directory(...)");
        }
        let toml::Value::Table(mut fields) = to_toml(fields)? else {
            bail!("`{function}(...)` takes keyword arguments");
        };
        let name = match fields.remove("name") {
            Some(toml::Value::String(name)) if !name.is_empty() => name,
            _ => bail!("`{function}(...)` needs a non-empty `name`"),
        };
        let default = fields.remove("build_setting_default").with_context(|| {
            format!("`{function}(name = \"{name}\")` needs a `build_setting_default`")
        })?;
        let mut flag = toml::Table::new();
        flag.insert("type".to_owned(), toml::Value::String(kind.to_owned()));
        flag.insert("default".to_owned(), default);
        if let Some(values) = fields.remove("values") {
            flag.insert("values".to_owned(), values);
        }
        if let Some(field) = fields.keys().next() {
            bail!("`{function}(...)` does not take `{field}`; it takes `name`, `build_setting_default`, and for strings `values`");
        }
        let flags = record
            .manifest()
            .entry("flags")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .context("`flags` is reserved for flag declarations")?;
        if flags.contains_key(&name) {
            bail!("flag `{name}` is declared twice");
        }
        flags.insert(name, toml::Value::Table(flag));
        Ok(NoneType)
    }

    fn _struo_select<'v>(branches: Value<'v>) -> anyhow::Result<Select> {
        if DictRef::from_value(branches).is_none() {
            bail!("select() takes a dict from configuration token to value");
        }
        Select::new(branches.to_json_value()?)
    }

    fn _struo_package_name<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<String> {
        Ok(recorder(eval)?.0.borrow().package.clone())
    }

    /// Starts declaring targets in `path` and returns the directory to go
    /// back to.
    fn _struo_enter<'v>(path: &str, eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<String> {
        let mut record = recorder(eval)?.0.borrow_mut();
        if record.loading > 0 {
            bail!("`directory(...)` declares targets, so call it from struo.star or from a function it calls, not at the top level of a loaded file");
        }
        let plain = Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
        let path = path.trim_end_matches('/');
        if path.is_empty() || !plain || path.split('/').any(|part| part.is_empty() || part == ".") {
            bail!("`directory(\"{path}\", ...)` takes a directory relative to the workspace root, such as \"apps/web\"; declare the root's own targets outside directory(...)");
        }
        record.packages.entry(path.to_owned()).or_default();
        Ok(std::mem::replace(&mut record.package, path.to_owned()))
    }

    fn _struo_leave<'v>(
        previous: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        previous.clone_into(&mut recorder(eval)?.0.borrow_mut().package);
        Ok(NoneType)
    }

    /// `package(default_visibility = [...])`: the `[package]` table.
    fn _struo_package<'v>(
        fields: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<NoneType> {
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        if record.loading > 0 {
            bail!("`package(...)` sets the defaults of one directory's targets, so call it from struo.star or from the function directory(...) names, not at the top level of a loaded file");
        }
        if record.manifest().contains_key("package") {
            bail!("`package(...)` is called twice; pass every field in one call");
        }
        if record.manifest().contains_key("target") {
            bail!("`package(...)` must come before the first target of its directory; move it above every target");
        }
        let toml::Value::Table(mut fields) = to_toml(fields)? else {
            bail!("`package(...)` takes keyword arguments");
        };
        if let Some(field) = fields.keys().find(|field| *field != "default_visibility") {
            bail!("`package(...)` does not take `{field}`; it takes `default_visibility`");
        }
        if let Some(visibility) = fields.get_mut("default_visibility") {
            normalize_visibility("package", visibility)?;
        }
        record
            .manifest()
            .insert("package".to_owned(), toml::Value::Table(fields));
        Ok(NoneType)
    }
}

pub(super) static GLOBALS: LazyLock<Globals> = LazyLock::new(|| {
    GlobalsBuilder::extended_by(&[
        LibraryExtension::StructType,
        LibraryExtension::Json,
        LibraryExtension::Print,
    ])
    .with(manifest_globals)
    .with(super::glob::globals)
    .with(super::depset::globals)
    .with(super::loop_function::globals)
    .with(super::native::globals)
    .build()
});

/// The file name of [`BUILT_INS`] in errors.
pub(super) const BUILT_INS_FILE: &str = "struo//star/builtins.star";

/// Functions every `struo.star` and every file it loads can call: one per
/// built-in target kind, the root settings, and the helpers.
pub(super) static BUILT_INS: LazyLock<Result<FrozenModule, String>> = LazyLock::new(|| {
    let mut source = HELPERS.to_owned();
    for (function, ..) in ROOT_SETTINGS {
        let _ = write!(
            source,
            "\ndef {function}(**fields):\n    _struo_setting(\"{function}\", fields)\n"
        );
    }
    let kinds = || crate::modules::built_in_target_kind_names().filter(|kind| !is_reserved(kind));
    // A helper named like a target kind, such as `loop(...)`, declares that
    // kind's targets itself.
    source.push_str(&declarers(
        kinds()
            .filter(|kind| !MANIFEST_HELPERS.contains(kind))
            .map(|kind| (kind, kind)),
    ));
    for helper_source in crate::modules::MANIFEST_HELPER_SOURCES.iter() {
        source.push('\n');
        source.push_str(helper_source);
    }
    source.push_str(&super::native::source(kinds()));
    freeze(BUILT_INS_FILE, source)
});

/// Every public function the manifest helper sources define.
static MANIFEST_HELPERS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    crate::modules::MANIFEST_HELPER_SOURCES
        .iter()
        .flat_map(|source| source.lines())
        .filter_map(|line| {
            line.strip_prefix("def ")?
                .split_once('(')
                .map(|(name, _)| name.trim())
        })
        .filter(|name| !name.starts_with('_'))
        .collect()
});

pub(super) fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "select"
            | "glob"
            | "package_name"
            | "package"
            | "directory"
            | "trigger"
            | "native"
            | "depset"
    ) || (MANIFEST_HELPERS.contains(&name)
        && !crate::modules::built_in_target_kind_names().any(|kind| kind == name))
        || ROOT_SETTINGS.iter().any(|(function, ..)| *function == name)
        || FLAG_DECLARERS.iter().any(|(function, _)| *function == name)
}

/// Starlark functions that declare a target of each `(symbol, kind)`.
pub(super) fn declarers<'a>(kinds: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut source = String::new();
    for (symbol, kind) in kinds {
        let _ = write!(
            source,
            "\ndef {symbol}(**fields):\n    _struo_target(\"{kind}\", fields)\n"
        );
    }
    source
}

pub(super) fn freeze(name: &str, source: String) -> Result<FrozenModule, String> {
    let ast =
        AstModule::parse(name, source, &Dialect::Standard).map_err(|error| error.to_string())?;
    Module::with_temp_heap(|module| {
        {
            let mut eval = Evaluator::new(&module);
            eval.eval_module(ast, &GLOBALS)
                .map_err(|error| error.to_string())?;
        }
        module.freeze().map_err(|error| format!("{error:?}"))
    })
}

/// One `[[target]]` table from a target kind call's keyword arguments.
pub(crate) fn target_table(kind: &str, fields: toml::Value) -> anyhow::Result<toml::Table> {
    let toml::Value::Table(fields) = fields else {
        bail!("`{kind}(...)` takes keyword arguments");
    };
    let mut target = toml::Table::new();
    let mut attrs = toml::Table::new();
    for (key, value) in fields {
        match key.as_str() {
            "name" => {
                target.insert(key, value);
            }
            "kind" => bail!("`{kind}(...)` already names its kind; remove `kind`"),
            "attrs" => {
                let toml::Value::Table(explicit) = value else {
                    bail!("`{kind}(attrs = ...)` takes a dict");
                };
                for (attr, value) in explicit {
                    if attrs.insert(attr.clone(), value).is_some() {
                        bail!("`{kind}(...)` sets `{attr}` both directly and in `attrs`");
                    }
                }
            }
            field if TARGET_FIELDS.contains(&field) => {
                let mut value = value;
                if field == "visibility" {
                    normalize_visibility(kind, &mut value)?;
                }
                target.insert(key, value);
            }
            _ => {
                if attrs.insert(key.clone(), value).is_some() {
                    bail!("`{kind}(...)` sets `{key}` both directly and in `attrs`");
                }
            }
        }
    }
    if !target.contains_key("name") {
        bail!("`{kind}(...)` needs a `name`");
    }
    target.insert("kind".to_owned(), toml::Value::String(kind.to_owned()));
    if !attrs.is_empty() {
        target.insert("attrs".to_owned(), toml::Value::Table(attrs));
    }
    Ok(target)
}

/// Rewrites Bazel's `//visibility:public` and `//visibility:private` in a
/// visibility list as Struo's `public` and `private`.
fn normalize_visibility(function: &str, value: &mut toml::Value) -> anyhow::Result<()> {
    let toml::Value::Array(entries) = value else {
        bail!("`{function}(...)` takes a list of strings for its visibility");
    };
    for entry in entries {
        let toml::Value::String(text) = entry else {
            bail!("`{function}(...)` takes a list of strings for its visibility");
        };
        match text.as_str() {
            "//visibility:public" => "public".clone_into(text),
            "//visibility:private" => "private".clone_into(text),
            _ => {}
        }
    }
    Ok(())
}

/// The TOML value of a Starlark value. A `None` dict entry means "unset"
/// and is dropped, as Bazel treats `None` attribute values.
fn to_toml(value: Value<'_>) -> anyhow::Result<toml::Value> {
    if let Some(select) = value.downcast_ref::<Select>() {
        return json_to_toml(select.to_manifest()?);
    }
    if value.get_type() == "depset" {
        bail!("a depset is not a manifest value; pass `depset.to_list()` instead");
    }
    if let Some(list) = ListRef::from_value(value) {
        return Ok(toml::Value::Array(
            list.iter().map(to_toml).collect::<anyhow::Result<_>>()?,
        ));
    }
    if let Some(dict) = DictRef::from_value(value) {
        let mut table = toml::Table::new();
        for (key, value) in dict.iter() {
            let key = key
                .unpack_str()
                .ok_or_else(|| anyhow!("dict keys must be strings, got `{key}`"))?;
            if value.is_none() {
                continue;
            }
            table.insert(key.to_owned(), to_toml(value)?);
        }
        return Ok(toml::Value::Table(table));
    }
    json_to_toml(value.to_json_value()?)
}

pub(crate) fn json_to_toml(value: serde_json::Value) -> anyhow::Result<toml::Value> {
    Ok(match value {
        serde_json::Value::Null => {
            bail!("`None` is only allowed as a keyword argument or dict value")
        }
        serde_json::Value::Bool(value) => toml::Value::Boolean(value),
        serde_json::Value::Number(number) => match number.as_i64() {
            Some(integer) => toml::Value::Integer(integer),
            None => toml::Value::Float(
                number
                    .as_f64()
                    .with_context(|| format!("number `{number}` does not fit in 64 bits"))?,
            ),
        },
        serde_json::Value::String(value) => toml::Value::String(value),
        serde_json::Value::Array(items) => toml::Value::Array(
            items
                .into_iter()
                .map(json_to_toml)
                .collect::<anyhow::Result<_>>()?,
        ),
        serde_json::Value::Object(entries) => {
            let mut table = toml::Table::new();
            for (key, value) in entries {
                if !value.is_null() {
                    table.insert(key, json_to_toml(value)?);
                }
            }
            toml::Value::Table(table)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_kinds_do_not_shadow_settings_or_helpers() {
        let shadowed = crate::modules::built_in_target_kind_names()
            .filter(|kind| is_reserved(kind))
            .collect::<Vec<_>>();
        assert!(shadowed.is_empty(), "{shadowed:?}");
        BUILT_INS.as_ref().unwrap();
    }

    #[test]
    fn invalid_values_name_the_call_that_declares_them() {
        use crate::starlark_manifest::tests::write;
        for (source, expected) in [
            (
                "workspace(projects = \"ios\")",
                "`projects` in `workspace(...)`: invalid type: string \"ios\", expected a sequence",
            ),
            (
                "infrastructure(name = \"team\", url = \"https://cache\")",
                "`infrastructure(name = \"team\")`: missing field `kind`",
            ),
            (
                "use_infrastructure(execution = {\"properties\": {\"os\": \"linux\"}})",
                "`execution` in `use_infrastructure(...)`: missing field `name`",
            ),
            (
                "filegroup(name = 5)",
                "`name` in a target: invalid type: integer `5`, expected a string",
            ),
            (
                "trigger(id = 5)",
                "`id` in `trigger(...)`: invalid type: integer `5`, expected a string",
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            write(temp.path(), "struo.star", source);
            let error = crate::load_workspace(temp.path()).unwrap_err().to_string();
            assert!(error.contains(expected), "{source}: {error}");
            assert!(!error.contains("TOML"), "{error}");
        }
    }

    #[test]
    fn manifest_helpers_are_reserved_unless_they_declare_a_kind() {
        assert!(is_reserved("edit"));
        assert!(is_reserved("secret_from_env"));
        assert!(!is_reserved("loop"));
        assert!(MANIFEST_HELPERS.contains(&"loop"));
    }

    #[test]
    fn package_sets_the_visibility_of_targets_that_do_not_set_their_own() {
        use crate::starlark_manifest::tests::{error, manifest, write};
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "pkg/struo.star",
            "package(default_visibility = [\"//visibility:private\"])\nc_library(name = \"a\")\nc_library(name = \"b\", visibility = [\"//visibility:public\"])\n",
        );
        let document = manifest(temp.path(), "pkg");
        assert_eq!(
            document["package"]["default_visibility"],
            toml::Value::Array(vec!["private".into()])
        );
        let source = toml::to_string(&document).unwrap();
        let targets =
            crate::manifest::load_toml_with("pkg/struo.star", &source, temp.path(), "pkg").unwrap();
        let visibility = targets
            .iter()
            .map(|target| (target.name.as_str(), target.visibility.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            visibility,
            [
                ("a", vec!["private".to_owned()]),
                ("b", vec!["public".to_owned()])
            ]
        );
        let invalid = "[package]\ndefault_visibility = [\"subtree:\"]\n";
        assert!(
            crate::manifest::load_toml_with("pkg/struo.star", invalid, temp.path(), "pkg")
                .unwrap_err()
                .to_string()
                .contains("default_visibility")
        );
        write(
            temp.path(),
            "tools/defs.star",
            "package(default_visibility = [\"public\"])\n",
        );
        for (source, expected) in [
            (
                "c_library(name = \"a\")\npackage(default_visibility = [\"public\"])\n",
                "before the first target",
            ),
            ("package()\npackage()\n", "called twice"),
            (
                "package(default_testonly = True)\n",
                "does not take `default_testonly`",
            ),
            (
                "load(\"../tools/defs.star\", \"x\")\n",
                "not at the top level of a loaded file",
            ),
        ] {
            write(temp.path(), "pkg/struo.star", source);
            let message = error(temp.path());
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn flags_settings_platforms_and_compatibility_write_the_shared_schema() {
        use crate::starlark_manifest::tests::{error, manifest, write};
        let temp = tempfile::tempdir().unwrap();
        let source = r#"
string_flag(name = "mode", build_setting_default = "fastbuild", values = ["fastbuild", "opt"])
bool_flag(name = "lto", build_setting_default = False)
int_flag(name = "jobs", build_setting_default = 2)
config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])
platform(name = "arm", os = "linux", arch = "aarch64", tokens = ["musl"], flags = {"mode": "opt"})
c_library(name = "a", target_compatible_with = select({"linux": [], "default": ["incompatible"]}))
"#;
        write(temp.path(), "struo.star", source);
        let document = manifest(temp.path(), "");
        let expected: toml::Table = toml::from_str(
            r#"
[flags.mode]
type = "string"
default = "fastbuild"
values = ["fastbuild", "opt"]
[flags.lto]
type = "bool"
default = false
[flags.jobs]
type = "int"
default = 2
[config_settings.linux_opt]
match_all = ["linux", "mode=opt"]
[platforms.arm]
os = "linux"
arch = "aarch64"
tokens = ["musl"]
flags = { mode = "opt" }
[[target]]
name = "a"
kind = "c_library"
target_compatible_with = { select = { linux = [], default = ["incompatible"] } }
"#,
        )
        .unwrap();
        assert_eq!(document, expected);
        crate::manifest::configuration_from_root_source(&toml::to_string(&document).unwrap())
            .unwrap();

        std::fs::remove_file(temp.path().join("struo.star")).unwrap();
        for (path, source, expected) in [
            ("pkg/struo.star", "bool_flag(name = \"x\", build_setting_default = True)\n", "outside directory(...)"),
            ("pkg/struo.star", "config_setting(name = \"x\", match_all = [\"linux\"])\n", "outside directory(...)"),
            ("struo.star", "string_flag(name = \"x\")\n", "build_setting_default"),
            ("struo.star", "bool_flag(name = \"x\", build_setting_default = True, scope = 1)\n", "does not take `scope`"),
            ("struo.star", "bool_flag(name = \"x\", build_setting_default = True)\nint_flag(name = \"x\", build_setting_default = 1)\n", "declared twice"),
        ] {
            write(temp.path(), path, source);
            let message = error(temp.path());
            assert!(message.contains(expected), "{source}: {message}");
            std::fs::remove_file(temp.path().join("struo.star")).unwrap();
        }
    }

    #[test]
    fn attributes_named_like_target_fields_go_through_attrs() {
        let fields = toml::Value::Table(toml::toml! {
            name = "web"
            deps = ["./lib"]
            command = "build"
            attrs = { dependencies = ["node_modules/**/*"] }
        });
        let target = target_table("nx_task", fields).unwrap();
        assert_eq!(target["deps"], toml::Value::Array(vec!["./lib".into()]));
        assert_eq!(
            target["attrs"]["dependencies"],
            toml::Value::Array(vec!["node_modules/**/*".into()])
        );
        assert_eq!(target["attrs"]["command"], toml::Value::from("build"));
        let duplicate = toml::Value::Table(toml::toml! {
            name = "web"
            command = "a"
            attrs = { command = "b" }
        });
        assert!(target_table("nx_task", duplicate).is_err());
    }
}
