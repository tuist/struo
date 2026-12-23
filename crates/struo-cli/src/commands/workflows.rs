//! `struo query workflows`: what a person or an event can start in a
//! repository, read from the root manifest and `workflows/` alone.
//!
//! It never walks the workspace, resolves a native project, or loads the
//! graph, so a host can ask it about a repository it has not built.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use struo_frontend::loops::LoopSpec;
use struo_frontend::{
    Diagnostic, Error, STARLARK_BUILD_FILE_NAME, TOML_BUILD_FILE_NAME, WORKFLOWS_PACKAGE,
};

use super::loops::git::git;
use super::triggers::Observation;

/// Where the definitions come from: the working tree, or a commit whose
/// manifests are laid out in a temporary directory.
struct Definitions {
    root: PathBuf,
    commit: Option<Commit>,
}

struct Commit {
    repository: PathBuf,
    revision: String,
    _tree: tempfile::TempDir,
}

pub(crate) fn list(workspace: &Path, at: Option<&str>, event: Option<Value>) -> Result<Value> {
    if event.is_some() && at.is_none() {
        bail!("an event needs `--at <commit>`, the commit whose definitions apply; the event's `revision` is only the commit under test");
    }
    let event = event.map(Observation::parse).transpose()?;
    let definitions = match at {
        Some(at) => Definitions::at(workspace, at)?,
        None => Definitions {
            root: workspace.to_path_buf(),
            commit: None,
        },
    };
    let mut workflows = Vec::new();
    let mut diagnostics = Vec::new();
    definitions.collect(event.as_ref(), &mut workflows, &mut diagnostics);
    let mut value = json!({
        "schema": "struo.workflows.v1",
        "workflows": workflows,
        "diagnostics": diagnostics,
    });
    if let Some(commit) = &definitions.commit {
        value["definition_revision"] = json!(commit.revision);
    }
    Ok(value)
}

/// One line per workflow, then what could not be read.
pub(crate) fn render(value: &Value) -> String {
    let empty = Vec::new();
    let entries = |key: &str| value[key].as_array().unwrap_or(&empty);
    let mut out = String::new();
    let width = |key: &str| {
        entries("workflows")
            .iter()
            .filter_map(|workflow| workflow[key].as_str())
            .map(str::len)
            .max()
            .unwrap_or_default()
    };
    let (id_width, source_width) = (width("id"), width("source"));
    if entries("workflows").is_empty() {
        out.push_str("workflows: none\n");
    }
    for workflow in entries("workflows") {
        let mut details = workflow["on"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .map(|on| {
                let refs = on["refs"].as_array().unwrap_or(&empty);
                std::iter::once(&on["event"])
                    .chain(refs)
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>();
        if let Some(inputs) = workflow["inputs"].as_object().filter(|map| !map.is_empty()) {
            let names = inputs.keys().map(String::as_str).collect::<Vec<_>>();
            details.push(format!("inputs: {}", names.join(", ")));
        }
        match (workflow["started"].as_bool(), workflow["reason"].as_str()) {
            (Some(true), _) => details.push("started".to_owned()),
            (_, Some(reason)) => details.push(format!("not started: {reason}")),
            _ => {}
        }
        let line = format!(
            "{:id_width$}  {:source_width$}  {}",
            workflow["id"].as_str().unwrap_or_default(),
            workflow["source"].as_str().unwrap_or_default(),
            details.join("; ")
        );
        let _ = writeln!(out, "{}", line.trim_end());
    }
    for diagnostic in entries("diagnostics") {
        let _ = writeln!(
            out,
            "error in {}: {}",
            diagnostic["path"].as_str().unwrap_or_default(),
            diagnostic["message"].as_str().unwrap_or_default()
        );
    }
    out
}

impl Definitions {
    /// Lays out the manifests of a commit and the files they load. It reads
    /// Git objects, so it also works in a bare repository.
    fn at(repository: &Path, at: &str) -> Result<Self> {
        super::loops::require_repository_root(repository)?;
        let revision = git(
            repository,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{at}^{{commit}}"),
            ],
        )?
        .trim()
        .to_owned();
        let tree = tempfile::tempdir().context("creating a directory for the definitions")?;
        for package in ["", WORKFLOWS_PACKAGE] {
            lay_out(repository, &revision, package, tree.path())?;
        }
        Ok(Self {
            root: tree.path().to_path_buf(),
            commit: Some(Commit {
                repository: repository.to_path_buf(),
                revision,
                _tree: tree,
            }),
        })
    }

    fn collect(
        &self,
        event: Option<&Observation>,
        workflows: &mut Vec<Value>,
        diagnostics: &mut Vec<Value>,
    ) {
        let root_path = self.manifest_path("");
        let triggers = struo_frontend::read_root_manifest(&self.root)
            .map_err(diagnostics_of)
            .and_then(|source| {
                struo_frontend::load_triggers_toml_str(&root_path, &source.unwrap_or_default())
            });
        match triggers {
            Ok(triggers) => {
                for trigger in triggers {
                    let mut record = json!({
                        "id": trigger.id,
                        "source": "trigger",
                        "path": root_path,
                        "on": [trigger.on],
                        "inputs": {},
                        "run": ["struo", "run", "--trigger", trigger.id],
                    });
                    if let Some(event) = event {
                        decide(&mut record, event.mismatch(&trigger.on));
                    }
                    workflows.push(record);
                }
            }
            // The root manifest also says how `workflows/` loads, so nothing
            // after it can be trusted.
            Err(errors) => {
                diagnostics.extend(errors.iter().map(|error| located(&root_path, error)));
                return;
            }
        }
        for package in ["", WORKFLOWS_PACKAGE] {
            let path = self.manifest_path(package);
            let targets = match struo_frontend::load_package_targets(&self.root, package) {
                Ok(targets) => targets.unwrap_or_default(),
                Err(error) => {
                    diagnostics.extend(
                        diagnostics_of(error)
                            .iter()
                            .map(|error| located(&path, error)),
                    );
                    continue;
                }
            };
            let loops = targets
                .into_iter()
                .filter(|target| target.kind == "loop")
                .collect::<Vec<_>>();
            for target in struo_frontend::graph_from_targets(&loops) {
                match self.loop_record(&target, &path) {
                    Ok(mut record) => {
                        if event.is_some() {
                            decide(
                                &mut record,
                                Some("a loop starts by name, not from an event".to_owned()),
                            );
                        }
                        workflows.push(record);
                    }
                    Err(error) => diagnostics.push(located(
                        &path,
                        &Diagnostic::new("workflow_loop_invalid", format!("{error:#}"))
                            .with_target(&target.label.id),
                    )),
                }
            }
        }
    }

    fn loop_record(&self, target: &struo_frontend::GraphTarget, path: &str) -> Result<Value> {
        let id = &target.label.id;
        let spec = LoopSpec::from_attrs(&target.attrs).map_err(|error| {
            anyhow::anyhow!("loop `{id}` has attributes Struo cannot read: {error}")
        })?;
        if spec.run.is_some() && path.ends_with(TOML_BUILD_FILE_NAME) {
            bail!("loop `{id}` names a function, which only a `struo.star` can declare; move the loop to `{WORKFLOWS_PACKAGE}/{STARLARK_BUILD_FILE_NAME}`");
        }
        let mut inputs = BTreeMap::new();
        for (name, schema) in &spec.inputs {
            let file = package_path(&target.label.package, schema);
            let text = self
                .read(&file)
                .and_then(|text| text.context("the file does not exist"))
                .with_context(|| {
                    format!("loop `{id}` reads the schema `{file}` for input `{name}`")
                })?;
            let schema: Value = serde_json::from_str(&text)
                .with_context(|| format!("the schema `{file}` of loop `{id}` is not JSON"))?;
            inputs.insert(name, schema);
        }
        Ok(json!({
            "id": id,
            "source": "loop",
            "path": path,
            "on": [],
            "inputs": inputs,
            "run": ["struo", "run", id],
        }))
    }

    /// A file of the definitions, never one outside the repository.
    fn read(&self, file: &str) -> Result<Option<String>> {
        if !is_plain(file) {
            bail!("the path leaves the package");
        }
        if let Some(commit) = &self.commit {
            return blob(&commit.repository, &commit.revision, file);
        }
        let path = self.root.join(file);
        if !path.is_file() {
            return Ok(None);
        }
        if !path.canonicalize()?.starts_with(self.root.canonicalize()?) {
            bail!("the path leaves the repository");
        }
        let bytes = super::triggers::read_file(&path)?;
        Ok(Some(
            String::from_utf8(bytes).context("the file is not UTF-8")?,
        ))
    }

    /// The manifest of `package`, for records and diagnostics.
    fn manifest_path(&self, package: &str) -> String {
        let starlark = package_path(package, STARLARK_BUILD_FILE_NAME);
        if self.root.join(&starlark).is_file() {
            starlark
        } else {
            package_path(package, TOML_BUILD_FILE_NAME)
        }
    }
}

fn decide(record: &mut Value, mismatch: Option<String>) {
    record["started"] = json!(mismatch.is_none());
    if let Some(reason) = mismatch {
        record["reason"] = json!(reason);
    }
}

fn diagnostics_of(error: Error) -> Vec<Diagnostic> {
    match error {
        Error::Triggers { diagnostics, .. } => diagnostics,
        error => vec![Diagnostic::new(
            "workflow_manifest_invalid",
            error.to_string(),
        )],
    }
}

fn located(path: &str, diagnostic: &Diagnostic) -> Value {
    let mut value = json!(diagnostic);
    value["path"] = json!(path);
    value
}

fn package_path(package: &str, file: &str) -> String {
    if package.is_empty() {
        file.to_owned()
    } else {
        format!("{package}/{file}")
    }
}

/// Whether `path` names a file below the directory it is joined to.
fn is_plain(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

/// Writes the package's manifests at `revision`, and every `.star` file they
/// load, below `tree`.
fn lay_out(repository: &Path, revision: &str, package: &str, tree: &Path) -> Result<()> {
    let mut pending = [TOML_BUILD_FILE_NAME, STARLARK_BUILD_FILE_NAME]
        .map(|name| package_path(package, name))
        .to_vec();
    let mut visited = BTreeSet::new();
    let mut globs = false;
    while let Some(file) = pending.pop() {
        if !visited.insert(file.clone()) {
            continue;
        }
        // Evaluation reports a loaded file that is missing.
        let Some(source) = blob(repository, revision, &file)? else {
            continue;
        };
        if Path::new(&file)
            .extension()
            .is_some_and(|extension| extension == "star")
        {
            globs |= source.contains("glob(");
            pending.extend(struo_frontend::starlark_loads(&file, &source));
        }
        write(tree, &file, source.as_bytes())?;
    }
    if globs {
        // `glob()` reads names only, so empty files answer it.
        let mut args = vec!["ls-tree", "-r", "-z", "--name-only", revision];
        if !package.is_empty() {
            args.extend(["--", package]);
        }
        for path in git(repository, &args)?.split('\0') {
            if is_plain(path) && !tree.join(path).exists() {
                write(tree, path, b"")?;
            }
        }
    }
    Ok(())
}

fn write(tree: &Path, file: &str, contents: &[u8]) -> Result<()> {
    let path = tree.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, contents).with_context(|| format!("writing `{file}`"))
}

/// A file as committed at `revision`, or `None` when the commit has none.
fn blob(repository: &Path, revision: &str, file: &str) -> Result<Option<String>> {
    let entry = git(repository, &["ls-tree", "-z", revision, "--", file])?;
    let Some((attributes, _)) = entry.split_once('\t') else {
        return Ok(None);
    };
    let mut attributes = attributes.split(' ');
    let (mode, kind, object) = (attributes.next(), attributes.next(), attributes.next());
    match (mode, kind, object) {
        (Some("120000"), ..) => {
            bail!("`{file}` is a symbolic link at {revision}, which Struo does not follow there")
        }
        (_, Some("blob"), Some(object)) => git(repository, &["cat-file", "blob", object]).map(Some),
        _ => Ok(None),
    }
}
