//! The globals a `struo.star` file evaluates with, and the record they fill.

use std::fmt::Write;
use std::sync::LazyLock;

use anyhow::{anyhow, bail, Context};
use starlark::environment::{FrozenModule, Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use starlark::values::dict::DictRef;
use starlark::values::list::ListRef;
use starlark::values::list_or_tuple::UnpackListOrTuple;
use starlark::values::none::NoneType;
use starlark::values::{Value, ValueLike};

use super::select::Select;

/// Target fields that `struo.toml` keeps outside `[target.attrs]`.
pub(super) const TARGET_FIELDS: [&str; 4] = ["srcs", "deps", "dependencies", "visibility"];

/// Root settings, as `function name -> (table, keyed by name)`. Each one
/// writes the `struo.toml` table of the same shape.
pub(super) const ROOT_SETTINGS: [(&str, &str, bool); 10] = [
    ("workspace", "workspace", false),
    ("modules", "modules", false),
    ("reporting", "reporting", false),
    ("local_cache", "local_cache", false),
    ("local_execution_state", "local_execution_state", false),
    ("coverage", "coverage", false),
    ("test_selection", "test_selection", false),
    ("use_infrastructure", "infrastructure", false),
    ("infrastructure", "infrastructures", true),
    ("toolchain", "toolchains", true),
];

const HELPERS: &str = r"
def select(branches):
    return _struo_select(branches)

def glob(include, exclude = [], allow_empty = None):
    return _struo_glob(list(include), list(exclude))

def package_name():
    return _struo_package()

def trigger(**fields):
    _struo_trigger(fields)
";

/// What evaluating one `struo.star` declared.
#[derive(Default)]
pub(super) struct Record {
    pub(super) root: std::path::PathBuf,
    pub(super) package: String,
    /// Each `glob(exclude = ...)` expansion, so loading notices files that
    /// start or stop matching.
    pub(super) globs: Vec<Glob>,
    /// Nonzero while a loaded file's top level runs.
    pub(super) loading: usize,
    pub(super) manifest: toml::Table,
}

pub(super) struct Glob {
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

fn recorder<'a>(eval: &Evaluator<'_, 'a, '_>) -> anyhow::Result<&'a Recorder> {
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
            bail!("`{kind}(...)` declares a target, so call it from a struo.star file or from a function it calls, not at the top level of a loaded file");
        }
        let target = target_table(kind, to_toml(fields)?)?;
        record
            .manifest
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
            bail!("`{function}(...)` is a workspace setting, so only the struo.star at the workspace root can call it");
        }
        let toml::Value::Table(mut fields) = to_toml(fields)? else {
            bail!("`{function}(...)` takes keyword arguments");
        };
        if !*keyed {
            if record.manifest.contains_key(*table) {
                bail!("`{function}(...)` is called twice; pass every field in one call");
            }
            record
                .manifest
                .insert((*table).to_owned(), toml::Value::Table(fields));
            return Ok(NoneType);
        }
        let name = match fields.remove("name") {
            Some(toml::Value::String(name)) if !name.is_empty() => name,
            _ => bail!("`{function}(...)` needs a non-empty `name`"),
        };
        let entries = record
            .manifest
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
        let fields = to_toml(fields)?;
        record
            .manifest
            .entry("trigger")
            .or_insert_with(|| toml::Value::Array(Vec::new()))
            .as_array_mut()
            .context("`trigger` is reserved for trigger(...)")?
            .push(fields);
        Ok(NoneType)
    }

    /// The files in the package that match `include` and no `exclude`
    /// pattern, as patterns that each match one file.
    fn _struo_glob<'v>(
        include: UnpackListOrTuple<String>,
        exclude: UnpackListOrTuple<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Vec<String>> {
        let (include, exclude) = (include.items, exclude.items);
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        let mut matches = crate::analysis::expand_globs_with_excludes(
            &record.root,
            &record.package,
            &include,
            &exclude,
        )?;
        matches.sort();
        matches.dedup();
        let prefix = if record.package.is_empty() {
            String::new()
        } else {
            format!("{}/", record.package)
        };
        let files = matches
            .iter()
            .map(|path| glob::Pattern::escape(path.strip_prefix(prefix.as_str()).unwrap_or(path)))
            .collect();
        record.globs.push(Glob {
            include,
            exclude,
            matches,
        });
        Ok(files)
    }

    fn _struo_select<'v>(branches: Value<'v>) -> anyhow::Result<Select> {
        if DictRef::from_value(branches).is_none() {
            bail!("select() takes a dict from configuration token to value");
        }
        Select::new(branches.to_json_value()?)
    }

    fn _struo_package<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<String> {
        Ok(recorder(eval)?.0.borrow().package.clone())
    }
}

pub(super) static GLOBALS: LazyLock<Globals> = LazyLock::new(|| {
    GlobalsBuilder::extended_by(&[
        LibraryExtension::StructType,
        LibraryExtension::Json,
        LibraryExtension::Print,
    ])
    .with(manifest_globals)
    .build()
});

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
    source.push_str(&declarers(
        crate::modules::built_in_target_kind_names()
            .filter(|kind| !is_reserved(kind))
            .map(|kind| (kind, kind)),
    ));
    freeze("struo//star/builtins.star", source)
});

pub(super) fn is_reserved(name: &str) -> bool {
    matches!(name, "select" | "glob" | "package_name" | "trigger")
        || ROOT_SETTINGS.iter().any(|(function, ..)| *function == name)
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
fn target_table(kind: &str, fields: toml::Value) -> anyhow::Result<toml::Table> {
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

/// The TOML value of a Starlark value. A `None` dict entry means "unset"
/// and is dropped, as Bazel treats `None` attribute values.
fn to_toml(value: Value<'_>) -> anyhow::Result<toml::Value> {
    if let Some(select) = value.downcast_ref::<Select>() {
        return json_to_toml(select.to_manifest()?);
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

fn json_to_toml(value: serde_json::Value) -> anyhow::Result<toml::Value> {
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
