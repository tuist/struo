//! Bazel's `native` module: the package helpers and one declarer per target
//! kind a file can call, as fields of one struct.

use std::fmt::Write;

use anyhow::Context;
use starlark::environment::{FrozenModule, GlobalsBuilder, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::structs::{AllocStruct, StructRef};
use starlark::values::{OwnedFrozenValue, Value};

use super::environment::recorder;

/// What `native.repository_name()` returns: the workspace's own repository,
/// named as Bazel names the main repository.
pub(super) const REPOSITORY_NAME: &str = "@";

/// Starlark that binds `native` to the helpers and the `kinds` declarers,
/// which the built-ins source defines first.
pub(super) fn source<'a>(kinds: impl Iterator<Item = &'a str>) -> String {
    let mut source = format!(
        "\ndef _repository_name():\n    return \"{REPOSITORY_NAME}\"\n\nnative = struct(\n    glob = glob,\n    package_name = package_name,\n    repository_name = _repository_name,\n    existing_rules = _struo_existing_rules,\n    existing_rule = _struo_existing_rule,\n"
    );
    for kind in kinds {
        let _ = writeln!(source, "    {kind} = {kind},");
    }
    source.push_str(")\n");
    source
}

/// A module whose only symbol is `native`, extended with the `(kind,
/// declarer)` pairs a file loads.
pub(super) fn extended(
    built_ins: &FrozenModule,
    loaded: &[(String, OwnedFrozenValue)],
) -> Result<FrozenModule, String> {
    let native = built_ins.get("native").map_err(|error| error.to_string())?;
    Module::with_temp_heap(|module| {
        let base = module.heap().access_owned_frozen_value(&native);
        let mut fields = StructRef::from_value(base)
            .ok_or("`native` is a struct")?
            .iter()
            .map(|(name, value)| (name.as_str().to_owned(), value))
            .collect::<Vec<_>>();
        for (kind, declarer) in loaded {
            let declarer = module.heap().access_owned_frozen_value(declarer);
            match fields.iter_mut().find(|(name, _)| name == kind) {
                Some(field) => field.1 = declarer,
                None => fields.push((kind.clone(), declarer)),
            }
        }
        module.set("native", module.heap().alloc(AllocStruct(fields)));
        module.freeze().map_err(|error| format!("{error:?}"))
    })
}

/// The targets declared so far in the package, by name, each a dict of its
/// `name`, `kind`, fields, and attributes.
fn existing(
    eval: &Evaluator<'_, '_, '_>,
) -> anyhow::Result<serde_json::Map<String, serde_json::Value>> {
    let mut record = recorder(eval)?.0.borrow_mut();
    let mut rules = serde_json::Map::new();
    for target in record
        .manifest()
        .get("target")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
    {
        let mut rule = target.clone();
        if let Some(toml::Value::Table(attrs)) = rule.remove("attrs") {
            rule.extend(attrs);
        }
        let name = rule
            .get("name")
            .and_then(toml::Value::as_str)
            .context("every target has a name")?
            .to_owned();
        rules.insert(name, serde_json::to_value(rule)?);
    }
    Ok(rules)
}

#[starlark_module]
pub(super) fn globals(builder: &mut GlobalsBuilder) {
    fn _struo_existing_rules<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<Value<'v>> {
        let rules = existing(eval)?;
        Ok(eval.heap().alloc(serde_json::Value::Object(rules)))
    }

    fn _struo_existing_rule<'v>(
        name: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let rule = existing(eval)?.remove(name);
        Ok(match rule {
            Some(rule) => eval.heap().alloc(rule),
            None => Value::new_none(),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::starlark_manifest::tests::{manifest, write};

    #[test]
    fn macros_declare_through_native_and_see_the_package_so_far() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "rules/stamp.star",
            "def _impl(ctx):\n    return {}\nrenamed = target_kind(kind = \"stamped_file\", impl = _impl)\n",
        );
        write(
            temp.path(),
            "tools/defs.star",
            r#"load("../rules/stamp.star", "renamed")

def lib_once(name):
    if native.existing_rule(name) == None:
        native.c_library(name = name, srcs = [name + ".c"])

def stamped(name):
    native.stamped_file(name = name)

def where():
    return native.package_name() + native.repository_name()
"#,
        );
        write(
            temp.path(),
            "pkg/struo.star",
            r#"load("../tools/defs.star", "lib_once", "stamped", "where")
c_library(name = "a", srcs = ["a.c"], copts = ["-O2"])
lib_once("a")
lib_once("b")
stamped("s")
rules = native.existing_rules()
c_library(
    name = "summary",
    names = sorted(rules.keys()),
    a = [rules["a"]["kind"], rules["a"]["copts"][0], rules["a"]["srcs"][0]],
    where = where(),
)
"#,
        );
        let targets = manifest(temp.path(), "pkg")["target"]
            .as_array()
            .unwrap()
            .clone();
        let declared = targets
            .iter()
            .map(|target| {
                format!(
                    "{}:{}",
                    target["name"].as_str().unwrap(),
                    target["kind"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            declared,
            [
                "a:c_library",
                "b:c_library",
                "s:stamped_file",
                "summary:c_library"
            ]
        );
        let summary = &targets[3]["attrs"];
        assert_eq!(
            summary["names"],
            toml::Value::Array(vec!["a".into(), "b".into(), "s".into()])
        );
        assert_eq!(
            summary["a"],
            toml::Value::Array(vec!["c_library".into(), "-O2".into(), "a.c".into()])
        );
        assert_eq!(summary["where"].as_str(), Some("pkg@"));
    }
}
