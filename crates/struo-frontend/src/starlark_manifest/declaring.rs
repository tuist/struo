//! Writes manifests for tests that compose what they declare as a document.

use std::path::Path;

use super::environment::{FLAG_DECLARERS, ROOT_SETTINGS};
use super::render::{call, directory_block, literal, target_values};
use crate::STARLARK_BUILD_FILE_NAME;

/// Writes the root `struo.star` that declares the TOML document `declared` in
/// `package`.
pub(crate) fn write_declaring(root: &Path, package: &str, declared: &str) {
    let body = render(&toml::from_str(declared).unwrap());
    let source = if package.is_empty() || body.is_empty() {
        body
    } else {
        directory_block("", package, &body)
    };
    std::fs::write(root.join(STARLARK_BUILD_FILE_NAME), source).unwrap();
}

fn render(document: &toml::Table) -> String {
    let mut calls = Vec::new();
    for (key, value) in document {
        match key.as_str() {
            "target" => {
                for target in value.as_array().unwrap() {
                    let target = target.as_table().unwrap();
                    let arguments = target_values(target)
                        .unwrap()
                        .into_iter()
                        .map(|(key, value)| (key, literal(&value, 1)))
                        .collect::<Vec<_>>();
                    calls.push(call(target["kind"].as_str().unwrap(), &arguments));
                }
            }
            "trigger" => {
                for trigger in value.as_array().unwrap() {
                    calls.push(plain_call("trigger", trigger));
                }
            }
            "package" => calls.push(plain_call("package", value)),
            "flags" => {
                for (name, flag) in value.as_table().unwrap() {
                    calls.push(flag_call(name, flag.as_table().unwrap()));
                }
            }
            setting => {
                let (function, _, keyed) = ROOT_SETTINGS
                    .iter()
                    .find(|(_, table, _)| *table == setting)
                    .unwrap_or_else(|| panic!("`{setting}` has no struo.star form"));
                if *keyed {
                    for (name, entry) in value.as_table().unwrap() {
                        let mut arguments = vec![name_argument(name)];
                        arguments.extend(keyword_arguments(entry));
                        calls.push(call(function, &arguments));
                    }
                } else {
                    calls.push(plain_call(function, value));
                }
            }
        }
    }
    calls.join("\n")
}

fn plain_call(function: &str, fields: &toml::Value) -> String {
    call(function, &keyword_arguments(fields))
}

fn flag_call(name: &str, flag: &toml::Table) -> String {
    let (function, _) = FLAG_DECLARERS
        .iter()
        .find(|(_, declared)| Some(*declared) == flag["type"].as_str())
        .unwrap();
    let mut arguments = vec![name_argument(name)];
    for (key, field) in flag.iter().filter(|(key, _)| *key != "type") {
        let key = if key == "default" {
            "build_setting_default"
        } else {
            key
        };
        arguments.push((key.to_owned(), literal(field, 1)));
    }
    call(function, &arguments)
}

fn name_argument(name: &str) -> (String, String) {
    ("name".to_owned(), literal(&name.into(), 1))
}

fn keyword_arguments(fields: &toml::Value) -> Vec<(String, String)> {
    fields
        .as_table()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), literal(value, 1)))
        .collect()
}
