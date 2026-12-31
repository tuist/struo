//! The graph target that a script file stands for, named by its path.
//!
//! Every reference to one script reaches the same target, so a script that
//! several others need runs once.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{Error, Result};
use crate::script::parse_script_annotations;
use crate::target::{AttrValue, Target};
use crate::ScriptAnnotations;

/// The kind of the target that a script file stands for.
pub const SCRIPT_FILE_KIND: &str = "script_file";

pub fn script_environment_target(id: &str, uses: &[String]) -> Target {
    let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
    Target {
        package: package.into(),
        name: name.into(),
        kind: "script_environment".into(),
        typed_attrs: [(
            "uses".into(),
            AttrValue::List(uses.iter().cloned().map(AttrValue::String).collect()),
        )]
        .into(),
        attrs: BTreeMap::new(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    }
}

/// The target for the script at the workspace-relative path `id`, or `None`
/// when no file with a shebang is there.
pub fn script_target(
    root: &Path,
    id: &str,
    loading: &mut crate::LoadingInputs,
) -> Result<Option<Target>> {
    let path = root.join(id);
    if !starts_with_shebang(&path) {
        return Ok(None);
    }
    loading.read_configuration(&path)?;
    let annotations = parse_script_annotations(&path, id)?;
    target_from_annotations(root, id, annotations).map(Some)
}

fn starts_with_shebang(path: &Path) -> bool {
    use std::io::Read as _;
    let mut start = [0; 2];
    path.is_file()
        && std::fs::File::open(path).is_ok_and(|mut file| file.read_exact(&mut start).is_ok())
        && &start == b"#!"
}

fn target_from_annotations(
    root: &Path,
    id: &str,
    annotations: ScriptAnnotations,
) -> Result<Target> {
    let (directory, name) = id.rsplit_once('/').unwrap_or(("", id));
    let resolve = |directive: &str, raw: &str| {
        workspace_path(directory, raw).ok_or_else(|| {
            script_error(
                id,
                format!("`# struo {directive} \"{raw}\"` leaves the workspace"),
            )
        })
    };
    let resolve_all = |directive: &str, values: &[String]| {
        values
            .iter()
            .map(|raw| resolve(directive, raw))
            .collect::<Result<Vec<_>>>()
    };

    let mut needs = resolve_all("needs", &annotations.needs)?;
    needs.sort();
    needs.dedup();
    ensure_scripts(root, id, &needs)?;
    let (files, patterns) = input_files(root, id, resolve_all("input", &annotations.inputs)?);
    let tools = annotations
        .tools
        .iter()
        .map(|binding| {
            let (variable, target) = binding.split_once('=').expect("validated tool binding");
            let target = target.strip_prefix("./").unwrap_or(target);
            (variable.to_string(), target.to_string())
        })
        .collect::<BTreeMap<_, _>>();

    let mut attrs = BTreeMap::from([
        ("path".to_string(), AttrValue::String(id.to_string())),
        (
            "runtime".to_string(),
            AttrValue::String(annotations.runtime),
        ),
        (
            "cwd".to_string(),
            AttrValue::String(resolve("cwd", annotations.cwd.as_deref().unwrap_or("."))?),
        ),
        (
            "uncached".to_string(),
            AttrValue::Bool(annotations.uncached),
        ),
    ]);
    for (name, values) in [
        ("runtime_args", annotations.runtime_args),
        ("inputs", files),
        ("input_patterns", patterns),
        ("outputs", resolve_all("output", &annotations.outputs)?),
        ("env", annotations.env_vars),
        ("uses", annotations.uses),
        ("fingerprints", annotations.fingerprints),
    ] {
        attrs.insert(
            name.to_string(),
            AttrValue::List(values.into_iter().map(AttrValue::String).collect()),
        );
    }
    for (name, value) in [
        ("remote", annotations.remote),
        ("output_symlinks", annotations.output_symlinks),
    ] {
        if let Some(value) = value {
            attrs.insert(name.to_string(), AttrValue::String(value));
        }
    }
    let mut dependency_edges = BTreeMap::new();
    if !tools.is_empty() {
        let mut targets = tools.values().cloned().collect::<Vec<_>>();
        targets.sort();
        targets.dedup();
        dependency_edges.insert("artifact_tools".to_string(), targets);
        attrs.insert(
            "tools".to_string(),
            AttrValue::Map(
                tools
                    .into_iter()
                    .map(|(variable, target)| (variable, AttrValue::String(target)))
                    .collect(),
            ),
        );
    }
    Ok(Target {
        package: directory.to_string(),
        kind: SCRIPT_FILE_KIND.to_string(),
        name: name.to_string(),
        deps: needs,
        dependency_edges,
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: attrs,
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    })
}

fn ensure_scripts(root: &Path, id: &str, needs: &[String]) -> Result<()> {
    if let Some(missing) = needs
        .iter()
        .find(|need| !starts_with_shebang(&root.join(need)))
    {
        return Err(script_error(
            id,
            format!(
                "`{missing}`, which it needs, is not a script. Paths in `# struo needs` are \
                 relative to the script's own directory, and the script must start with `#!`"
            ),
        ));
    }
    Ok(())
}

/// The files the script `id` reads, itself among them, and the patterns that
/// stand for more. A directory becomes a pattern for every file inside it.
fn input_files(root: &Path, id: &str, inputs: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut files = vec![id.to_string()];
    let mut patterns = Vec::new();
    for path in inputs {
        if path.contains(['*', '?', '[']) {
            patterns.push(path);
        } else if path.is_empty() {
            patterns.push("**/*".to_string());
        } else if root.join(&path).is_dir() {
            patterns.push(format!("{}/**/*", glob::Pattern::escape(&path)));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files.dedup();
    (files, patterns)
}

/// `raw`, which is relative to `directory`, as a workspace-relative path, or
/// `None` when it leaves the workspace.
fn workspace_path(directory: &str, raw: &str) -> Option<String> {
    if raw.starts_with('/') || Path::new(raw).is_absolute() {
        return None;
    }
    let mut parts = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn script_error(id: &str, message: String) -> Error {
    Error::Eval {
        path: id.to_string(),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn load(root: &Path, id: &str) -> Result<Option<Target>> {
        script_target(root, id, &mut crate::LoadingInputs::default())
    }

    #[test]
    fn header_paths_resolve_from_the_scripts_directory() {
        let tmp = tempfile::TempDir::new().unwrap();
        write(tmp.path(), "src/a.txt", "a");
        write(tmp.path(), "tools/gen.sh", "#!/bin/sh\n");
        write(
            tmp.path(),
            "scripts/build.sh",
            "#!/usr/bin/env bash\n# struo input \"../src\"\n# struo input \"*.cfg\"\n# struo input \"../one.txt\"\n# struo needs \"../tools/gen.sh\"\n# struo output \"../dist/\"\n",
        );

        let target = load(tmp.path(), "scripts/build.sh").unwrap().unwrap();

        assert_eq!(target.id(), "scripts/build.sh");
        assert_eq!(target.deps, ["tools/gen.sh"]);
        let list = |name: &str| match &target.typed_attrs[name] {
            AttrValue::List(values) => values
                .iter()
                .filter_map(AttrValue::as_str)
                .collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(list("inputs"), ["one.txt", "scripts/build.sh"]);
        assert_eq!(list("input_patterns"), ["src/**/*", "scripts/*.cfg"]);
        assert_eq!(list("outputs"), ["dist"]);
        assert_eq!(target.typed_attrs["cwd"].as_str(), Some("scripts"));
    }

    #[test]
    fn only_a_file_with_a_shebang_is_a_script() {
        let tmp = tempfile::TempDir::new().unwrap();
        write(tmp.path(), "notes.txt", "# struo input \"a\"\n");

        assert!(load(tmp.path(), "notes.txt").unwrap().is_none());
        assert!(load(tmp.path(), "missing.sh").unwrap().is_none());
    }

    #[test]
    fn paths_outside_the_workspace_and_missing_needs_fail() {
        let tmp = tempfile::TempDir::new().unwrap();
        write(
            tmp.path(),
            "a/out.sh",
            "#!/bin/sh\n# struo output \"../../x\"\n",
        );
        write(
            tmp.path(),
            "a/need.sh",
            "#!/bin/sh\n# struo needs \"gone.sh\"\n",
        );

        let outside = load(tmp.path(), "a/out.sh").unwrap_err().to_string();
        assert!(outside.contains("leaves the workspace"), "{outside}");
        let missing = load(tmp.path(), "a/need.sh").unwrap_err().to_string();
        assert!(missing.contains("`a/gone.sh`"), "{missing}");
    }
}
