//! The root `struo.star`: Starlark that declares every target and workspace
//! setting.
//!
//! It evaluates to one document per directory it declares targets in, so
//! every reader of a manifest, from settings to validation, sees one shape.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use starlark::environment::{FrozenModule, Module};
use starlark::eval::{Evaluator, ReturnFileLoader};
use starlark::syntax::ast::{ArgumentP, AssignTarget, AstLiteral, Expr, Stmt};
use starlark::syntax::{AstModule, Dialect};

use crate::error::{Error, Result};
use crate::{LoadingInputs, STARLARK_BUILD_FILE_NAME};

#[cfg(test)]
mod declaring;
mod depset;
mod edit;
mod environment;
mod example;
mod glob;
mod loop_function;
mod native;
mod render;
mod select;

#[cfg(test)]
pub(crate) use declaring::write_declaring;
pub use edit::EditableManifest;
pub use example::{add_example_targets, example_packages};
pub use loop_function::{Call, CallKind, CallOutcome, LoopFunction, Progress, RecordedCall};

pub(crate) use environment::invalid_declaration;
use environment::{declarers, freeze, Record, Recorder, BUILT_INS, GLOBALS};

/// Starlark for `struo.star` and the files it loads. People and agents write
/// loops and conditions at the top level first, and reach for f-strings.
const DIALECT: Dialect = Dialect {
    enable_top_level_stmt: true,
    enable_f_strings: true,
    ..Dialect::Standard
};

const MAX_CALL_DEPTH: usize = 64;
const MAX_TICKS: u64 = 100_000_000;
const MAX_HEAP_BYTES: usize = 256 * 1024 * 1024;

/// What the root `struo.star` declares: the TOML document of every
/// directory it names, by workspace-relative path, with the workspace's own
/// under the empty path. `None` when the workspace has no `struo.star`.
pub(crate) type Manifests = BTreeMap<String, String>;

/// Every file read and every `glob()` is recorded.
pub(crate) fn read_manifests(
    root: &Path,
    loading: &mut LoadingInputs,
) -> Result<Option<Manifests>> {
    read_manifests_with(root, &mut Reader::Recorded(loading))
}

/// [`read_manifests`] for a caller that does not keep loading provenance.
pub(crate) fn read_manifests_unrecorded(root: &Path) -> Result<Option<Manifests>> {
    read_manifests_with(root, &mut Reader::Plain)
}

/// The workspace's own settings and targets.
pub(crate) fn read_root(root: &Path, loading: &mut LoadingInputs) -> Result<Option<String>> {
    Ok(read_manifests(root, loading)?.and_then(|mut manifests| manifests.remove("")))
}

/// [`read_root`] for a caller that does not keep loading provenance.
pub(crate) fn read_root_unrecorded(root: &Path) -> Result<Option<String>> {
    Ok(read_manifests_unrecorded(root)?.and_then(|mut manifests| manifests.remove("")))
}

/// What the workspace declares when its `struo.star` holds `source`, without
/// writing it.
fn read_manifests_overlay(root: &Path, source: &str) -> Result<Manifests> {
    let path = root.join(STARLARK_BUILD_FILE_NAME);
    Ok(read_manifests_with(root, &mut Reader::Overlay(&path, source))?.unwrap_or_default())
}

fn read_manifests_with(root: &Path, reader: &mut Reader) -> Result<Option<Manifests>> {
    if !reader.exists(&root.join(STARLARK_BUILD_FILE_NAME))? {
        return Ok(None);
    }
    if let Some(manifests) = evaluated_before(root, reader) {
        return Ok(Some(manifests));
    }
    let mut session = Session::new(root, reader);
    session.evaluate(STARLARK_BUILD_FILE_NAME, true)?;
    let sources = std::mem::take(&mut session.sources);
    let mut record = session.recorder.0.into_inner();
    // A `glob()` answer depends on the file tree, so only sources that
    // expand none are reused.
    let reusable = record.globs.is_empty();
    if let Reader::Recorded(loading) = &mut *reader {
        for glob in record.globs {
            loading.record_resolver_files(
                root,
                &glob.package,
                &glob.include,
                &glob.exclude,
                glob.matches,
            )?;
        }
    }
    record.packages.entry(String::new()).or_default();
    let manifests = record
        .packages
        .into_iter()
        .map(|(package, manifest)| {
            let source = toml::to_string(&manifest).map_err(|error| Error::Eval {
                path: STARLARK_BUILD_FILE_NAME.to_owned(),
                message: error.to_string(),
            })?;
            Ok((package, source))
        })
        .collect::<Result<Manifests>>()?;
    if reusable {
        *EVALUATED.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((root.to_path_buf(), sources, manifests.clone()));
    }
    Ok(Some(manifests))
}

/// The last evaluation in this process: the root, every file it read, and
/// what it declared. One command asks for the manifest many times.
type Evaluated = Option<(PathBuf, Vec<(String, String)>, Manifests)>;
static EVALUATED: Mutex<Evaluated> = Mutex::new(None);

/// The last evaluation of `root`, when every file it read is unchanged.
/// Reading the files again also records them in loading provenance.
fn evaluated_before(root: &Path, reader: &mut Reader) -> Option<Manifests> {
    let last = EVALUATED.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, sources, manifests) = last.as_ref().filter(|(known, ..)| known == root)?;
    sources
        .iter()
        .all(|(file, source)| read(root, file, reader).is_ok_and(|now| now == *source))
        .then(|| manifests.clone())
}

/// Rule modules that the root `struo.star` loads, directly or through other
/// loaded files. They join the workspace's project modules, so a loaded
/// target kind needs no `modules(...)` entry.
pub(crate) fn loaded_rule_modules(
    root: &Path,
    loading: Option<&mut LoadingInputs>,
) -> Result<BTreeSet<String>> {
    Ok(loaded_files(root, loading)?.0)
}

/// The `.star` files that the root `struo.star` loads, directly or through
/// other loaded files: the ones that export target kinds, then all of them,
/// with the root file itself.
pub(crate) fn loaded_files(
    root: &Path,
    loading: Option<&mut LoadingInputs>,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let mut reader = loading.map_or(Reader::Plain, Reader::Recorded);
    let mut rule_modules = BTreeSet::new();
    let mut visited = BTreeSet::new();
    if !reader.exists(&root.join(STARLARK_BUILD_FILE_NAME))? {
        return Ok((rule_modules, visited));
    }
    let mut pending = vec![STARLARK_BUILD_FILE_NAME.to_owned()];
    while let Some(file) = pending.pop() {
        if !visited.insert(file.clone()) {
            continue;
        }
        let ast = parse(&file, read(root, &file, &mut reader)?)?;
        if file != STARLARK_BUILD_FILE_NAME && !exported_kinds(&ast).is_empty() {
            rule_modules.insert(file);
            continue;
        }
        for load in ast.loads() {
            pending.push(resolve_load(&file, load.module_id)?);
        }
    }
    Ok((rule_modules, visited))
}

/// The workspace-relative files that the `.star` file `path` holding `source`
/// loads. Empty when it does not parse, which evaluating it reports.
#[must_use]
pub fn starlark_loads(path: &str, source: &str) -> Vec<String> {
    parse(path, source.to_owned()).map_or_default(|ast| {
        ast.loads()
            .into_iter()
            .filter_map(|load| resolve_load(path, load.module_id).ok())
            .collect()
    })
}

/// Reads files, recording them in loading provenance when there is one.
enum Reader<'a> {
    Recorded(&'a mut LoadingInputs),
    Plain,
    /// Reads one file from memory instead of from disk.
    Overlay(&'a Path, &'a str),
}

impl Reader<'_> {
    fn read(&mut self, path: &Path) -> Result<Option<String>> {
        match self {
            Self::Recorded(loading) => loading.read_configuration(path),
            Self::Overlay(overlaid, source) if *overlaid == path => Ok(Some((*source).to_owned())),
            Self::Plain | Self::Overlay(..) => crate::loading::read_bounded(path),
        }
    }

    fn exists(&mut self, path: &Path) -> Result<bool> {
        match self {
            Self::Recorded(loading) => loading.path_exists(path),
            Self::Overlay(overlaid, _) if *overlaid == path => Ok(true),
            Self::Plain | Self::Overlay(..) => path.try_exists().map_err(|source| Error::Read {
                path: path.display().to_string(),
                source,
            }),
        }
    }
}

struct Session<'a, 'r> {
    root: &'a Path,
    reader: &'a mut Reader<'r>,
    evaluated: BTreeMap<String, FrozenModule>,
    /// Every file read, in order.
    sources: Vec<(String, String)>,
    /// The `symbol -> kind` pairs each loaded rule module exports.
    rule_kinds: BTreeMap<String, BTreeMap<String, String>>,
    stack: Vec<String>,
    recorder: Recorder,
}

impl<'a, 'r> Session<'a, 'r> {
    fn new(root: &'a Path, reader: &'a mut Reader<'r>) -> Self {
        Self {
            root,
            reader,
            evaluated: BTreeMap::new(),
            sources: Vec::new(),
            rule_kinds: BTreeMap::new(),
            stack: Vec::new(),
            recorder: Recorder(RefCell::new(Record {
                root: root.to_path_buf(),
                ..Record::default()
            })),
        }
    }

    fn evaluate(&mut self, file: &str, is_manifest: bool) -> Result<FrozenModule> {
        if let Some(module) = self.evaluated.get(file) {
            return Ok(module.clone());
        }
        if self.stack.iter().any(|entry| entry == file) {
            return Err(Error::Eval {
                path: file.to_owned(),
                message: format!("load cycle: {} -> {file}", self.stack.join(" -> ")),
            });
        }
        let source = read(self.root, file, self.reader)?;
        self.sources.push((file.to_owned(), source.clone()));
        let ast = parse(file, source)?;
        let kinds = exported_kinds(&ast);
        if !is_manifest && !kinds.is_empty() {
            let module = freeze(
                file,
                declarers(
                    kinds
                        .iter()
                        .map(|(symbol, kind)| (symbol.as_str(), kind.as_str())),
                ),
            )
            .map_err(|message| Error::Eval {
                path: file.to_owned(),
                message,
            })?;
            self.evaluated.insert(file.to_owned(), module.clone());
            self.rule_kinds.insert(file.to_owned(), kinds);
            return Ok(module);
        }
        self.stack.push(file.to_owned());
        let mut dependencies = Vec::new();
        let mut loaded_kinds = Vec::new();
        for load in ast.loads() {
            let resolved = resolve_load(file, load.module_id)?;
            let module = self.evaluate(&resolved, false)?;
            for (_, symbol) in &load.symbols {
                if let Some(kind) = self.rule_kinds.get(&resolved).and_then(|k| k.get(*symbol)) {
                    let declarer = module.get(symbol).map_err(|error| Error::Eval {
                        path: resolved.clone(),
                        message: error.to_string(),
                    })?;
                    loaded_kinds.push((kind.clone(), declarer));
                }
            }
            dependencies.push((load.module_id.to_owned(), module));
        }
        self.stack.pop();
        let built_ins = BUILT_INS.as_ref().map_err(|message| Error::Eval {
            path: file.to_owned(),
            message: message.clone(),
        })?;
        let native = (!loaded_kinds.is_empty())
            .then(|| native::extended(built_ins, &loaded_kinds))
            .transpose()
            .map_err(|message| Error::Eval {
                path: file.to_owned(),
                message,
            })?;
        let modules = dependencies
            .iter()
            .map(|(literal, module)| (literal.as_str(), module))
            .collect::<HashMap<_, _>>();
        let loader = ReturnFileLoader { modules: &modules };
        let recorder = &self.recorder;
        if !is_manifest {
            recorder.0.borrow_mut().loading += 1;
        }
        let module = Module::with_temp_heap(|module| {
            module.import_public_symbols(built_ins);
            if let Some(native) = &native {
                module.import_public_symbols(native);
            }
            {
                let mut eval = Evaluator::new(&module);
                eval.set_loader(&loader);
                eval.extra = Some(recorder);
                eval.set_max_callstack_size(MAX_CALL_DEPTH)
                    .and_then(|()| eval.set_max_tick_count(MAX_TICKS))
                    .and_then(|()| eval.set_max_heap_size(MAX_HEAP_BYTES))
                    .map_err(|error| error.to_string())?;
                eval.eval_module(ast, &GLOBALS)
                    .map_err(|error| error.to_string())?;
            }
            module.freeze().map_err(|error| format!("{error:?}"))
        });
        if !is_manifest {
            recorder.0.borrow_mut().loading -= 1;
        }
        let module = module.map_err(|message| Error::Eval {
            path: file.to_owned(),
            message,
        })?;
        self.evaluated.insert(file.to_owned(), module.clone());
        Ok(module)
    }
}

fn read(root: &Path, file: &str, reader: &mut Reader) -> Result<String> {
    let path = root.join(file);
    if path.exists() {
        let canonical = |path: &Path| {
            std::fs::canonicalize(path).map_err(|source| Error::Read {
                path: path.display().to_string(),
                source,
            })
        };
        let (resolved, root) = (canonical(&path)?, canonical(root)?);
        if !resolved.starts_with(&root) || resolved.starts_with(root.join(".struo")) {
            return Err(Error::Eval {
                path: file.to_owned(),
                message: format!("`{file}` resolves outside the workspace"),
            });
        }
    }
    reader.read(&path)?.ok_or_else(|| Error::Eval {
        path: file.to_owned(),
        message: format!("`{file}` does not exist"),
    })
}

fn parse(file: &str, source: String) -> Result<AstModule> {
    AstModule::parse(file, source, &DIALECT).map_err(|error| Error::Parse {
        path: file.to_owned(),
        message: error.to_string(),
    })
}

/// Public top-level `symbol = target_kind(...)` or `rule(...)` bindings, with
/// the kind each one declares.
fn exported_kinds(ast: &AstModule) -> BTreeMap<String, String> {
    let mut kinds = BTreeMap::new();
    let statements = match &ast.statement().node {
        Stmt::Statements(statements) => statements.iter().collect::<Vec<_>>(),
        _ => vec![ast.statement()],
    };
    for statement in statements {
        let Stmt::Assign(assignment) = &statement.node else {
            continue;
        };
        let AssignTarget::Identifier(symbol) = &assignment.lhs.node else {
            continue;
        };
        let Expr::Call(function, arguments) = &assignment.rhs.node else {
            continue;
        };
        let Expr::Identifier(function) = &function.node else {
            continue;
        };
        let symbol = &symbol.node.ident;
        if !matches!(function.node.ident.as_str(), "target_kind" | "rule")
            || symbol.starts_with('_')
        {
            continue;
        }
        let kind = arguments
            .args
            .iter()
            .find_map(|argument| match &argument.node {
                ArgumentP::Named(name, value) if name.node == "kind" => match &value.node {
                    Expr::Literal(AstLiteral::String(kind)) => Some(kind.node.clone()),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_else(|| symbol.clone());
        kinds.insert(symbol.clone(), kind);
    }
    kinds
}

/// The workspace-relative path a `load` in `from` names. Paths are
/// workspace-relative, or start with `./` or `../` to resolve from the
/// loading file's directory.
fn resolve_load(from: &str, literal: &str) -> Result<String> {
    let invalid = |reason: &str| Error::Eval {
        path: from.to_owned(),
        message: format!("load(\"{literal}\") {reason}"),
    };
    if literal.starts_with("//") || literal.starts_with('@') || literal.contains(':') {
        let suggestion = literal
            .trim_start_matches('@')
            .trim_start_matches("//")
            .replacen(':', "/", 1);
        return Err(invalid(&format!(
            "uses a Bazel label; write a workspace-relative path such as load(\"{suggestion}\", ...)"
        )));
    }
    if Path::new(literal)
        .extension()
        .is_none_or(|extension| extension != "star")
    {
        return Err(invalid("must name a `.star` file"));
    }
    let base = if literal.starts_with("./") || literal.starts_with("../") {
        from.rsplit_once('/').map_or("", |(directory, _)| directory)
    } else {
        ""
    };
    let mut parts = base
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for component in Path::new(literal).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts
                    .pop()
                    .ok_or_else(|| invalid("leaves the workspace root"))?;
            }
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(|| invalid("is not UTF-8"))?;
                if part == ".struo" {
                    return Err(invalid("points into `.struo`, which holds Struo state"));
                }
                parts.push(part);
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(invalid("must be relative to the workspace root"));
            }
        }
    }
    Ok(parts.join("/"))
}

fn package_path(package: &str, file: &str) -> String {
    if package.is_empty() {
        file.to_owned()
    } else {
        format!("{package}/{file}")
    }
}

#[cfg(test)]
mod tests {
    use super::edit::{flatten, span};
    use super::*;

    /// `source` as a file that defines `targets()`, with its loads
    /// outside the function.
    fn as_function(path: &str, source: &str) -> Result<String> {
        let ast = parse(path, source.to_owned())?;
        let mut loads = String::new();
        let mut body = source.to_owned();
        for statement in flatten(ast.statement()).iter().rev() {
            if matches!(statement.node, Stmt::Load(_)) {
                let (begin, end) = span(source, statement);
                loads.insert_str(0, &format!("{}\n", &source[begin..end]));
                body.replace_range(begin..end, "");
            }
        }
        let mut function = String::from("def targets():\n");
        let mut quote: Option<&str> = None;
        for line in body.trim().lines() {
            if quote.is_none() && !line.trim().is_empty() {
                function.push_str("    ");
            }
            function.push_str(line);
            function.push('\n');
            let mut rest = line;
            loop {
                let next = match quote {
                    Some(open) => rest.find(open).map(|at| (at, open)),
                    None => ["\"\"\"", "'''"]
                        .into_iter()
                        .filter_map(|mark| rest.find(mark).map(|at| (at, mark)))
                        .min(),
                };
                let Some((at, mark)) = next else { break };
                quote = if quote.is_none() { Some(mark) } else { None };
                rest = &rest[at + 3..];
            }
        }
        if parse(path, function.clone()).is_err() || flatten(ast.statement()).is_empty() {
            function.push_str("    pass\n");
        }
        Ok(if loads.is_empty() {
            function
        } else {
            format!("{loads}\n{function}")
        })
    }

    /// Writes a file. What a test declares in `pkg/struo.star` becomes the
    /// function that the root `struo.star` declares `pkg` with.
    pub(super) fn write(root: &Path, path: &str, contents: &str) {
        if let Some(package) = path.strip_suffix("/struo.star") {
            let source = as_function(path, contents).unwrap_or_else(|_| contents.to_owned());
            write(root, &format!("{package}/targets.star"), &source);
            return write(
                root,
                "struo.star",
                &format!("load(\"{package}/targets.star\", \"targets\")\ndirectory(\"{package}\", targets)\n"),
            );
        }
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub(super) fn manifest(root: &Path, package: &str) -> toml::Table {
        toml::from_str(&read_manifests_unrecorded(root).unwrap().unwrap()[package]).unwrap()
    }

    pub(super) fn error(root: &Path) -> String {
        read_manifests_unrecorded(root).unwrap_err().to_string()
    }

    #[test]
    fn top_level_loops_conditions_and_f_strings_declare_targets() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "struo.star",
            r#"for name in ["a", "b", "c"]:
    if name != "b":
        filegroup(name = f"{name}_files")
"#,
        );
        let expected: toml::Table = toml::from_str(
            r#"
[[target]]
name = "a_files"
kind = "filegroup"
[[target]]
name = "c_files"
kind = "filegroup"
"#,
        )
        .unwrap();
        assert_eq!(manifest(temp.path(), ""), expected);
    }

    #[test]
    fn a_reused_evaluation_notices_edits_and_records_what_it_read() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "names.star", "NAME = \"a\"\n");
        write(
            temp.path(),
            "struo.star",
            "load(\"names.star\", \"NAME\")\nfilegroup(name = NAME)\n",
        );
        let name = || manifest(temp.path(), "")["target"][0]["name"].clone();
        assert_eq!(name(), "a".into());

        let mut loading = LoadingInputs::default();
        read_manifests(temp.path(), &mut loading).unwrap();
        loading.validate_current().unwrap();

        write(temp.path(), "names.star", "NAME = \"b\"\n");
        assert!(loading.validate_current().is_err());
        assert_eq!(name(), "b".into());
    }

    #[test]
    fn load_refuses_files_that_resolve_outside_the_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "evil.star", "lib = 1\n");
        write(
            temp.path(),
            "pkg/struo.star",
            "load(\"./link.star\", \"lib\")\n",
        );
        std::os::unix::fs::symlink(
            outside.path().join("evil.star"),
            temp.path().join("pkg/link.star"),
        )
        .unwrap();
        assert!(error(temp.path()).contains("resolves outside the workspace"));
    }

    #[test]
    fn select_sums_fold_lists_into_branches_and_keep_two_selects_apart() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "app/struo.star",
            r#"
OPT = select({"release": ["-O2"], "default": []})
c_library(
    name = "app",
    srcs = ["a.c"],
    deps = ["./base"] + select({"linux": ["./linux"], "default": []}) + ["./tail"],
    copts = ["-Wall"] + OPT + select({"linux": ["-fPIC"], "default": []}),
)
"#,
        );
        let expected: toml::Table = toml::from_str(
            r#"
[[target]]
name = "app"
kind = "c_library"
srcs = ["a.c"]
deps = { select = { linux = ["./base", "./linux", "./tail"], default = ["./base", "./tail"] } }
[target.attrs]
copts = { concat = [
    ["-Wall"],
    { select = { release = ["-O2"], default = [] } },
    { select = { linux = ["-fPIC"], default = [] } },
] }
"#,
        )
        .unwrap();
        assert_eq!(manifest(temp.path(), "app"), expected);
    }

    #[test]
    fn adding_a_list_to_a_select_of_strings_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "app/struo.star",
            "c_library(name = \"app\", srcs = [\"a.c\"], copts = select({\"default\": \"-O2\"}) + [\"-g\"])\n",
        );
        assert!(error(temp.path())
            .contains("adds a list to select() only when every branch is one too"));
    }

    #[test]
    fn select_sums_of_strings_fold_or_concat_as_in_bazel() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "app/struo.star",
            r#"
genrule(
    name = "one",
    outs = ["one.txt"],
    cmd = "echo " + select({"release": "fast", "default": "slow"}) + " > $@",
)
genrule(
    name = "two",
    outs = ["two.txt"],
    cmd = select({"release": "a", "default": "b"}) + select({"linux": "c", "default": "d"}),
)
"#,
        );
        let expected: toml::Table = toml::from_str(
            r#"
[[target]]
name = "one"
kind = "genrule"
[target.attrs]
outs = ["one.txt"]
cmd = { select = { release = "echo fast > $@", default = "echo slow > $@" } }

[[target]]
name = "two"
kind = "genrule"
[target.attrs]
outs = ["two.txt"]
cmd = { concat = [
    { select = { release = "a", default = "b" } },
    { select = { linux = "c", default = "d" } },
] }
"#,
        )
        .unwrap();
        assert_eq!(manifest(temp.path(), "app"), expected);
        write(
            temp.path(),
            "app/struo.star",
            "genrule(name = \"x\", outs = [\"x\"], cmd = select({\"default\": [\"a\"]}) + \"b\")\n",
        );
        assert!(error(temp.path())
            .contains("adds a string to select() only when every branch is one too"));
    }

    #[test]
    fn kind_calls_become_targets_with_their_fields_and_attrs() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "app/src/main.rs", "");
        write(temp.path(), "app/src/cli/args.rs", "");
        write(
            temp.path(),
            "app/struo.star",
            r#"
rust_binary(
    name = "app",
    srcs = glob(["src/**/*.rs"]),
    deps = select({"linux": ["../linux/support"], "default": ["./portable"]}),
    visibility = ["private"],
    crate_root = "src/main.rs",
    edition = "2024",
    rustc_flags = None,
)
"#,
        );
        let expected: toml::Table = toml::from_str(
            r#"
[[target]]
name = "app"
kind = "rust_binary"
srcs = ["src/cli/args.rs", "src/main.rs"]
visibility = ["private"]
deps = { select = { linux = ["../linux/support"], default = ["./portable"] } }
attrs = { crate_root = "src/main.rs", edition = "2024" }
"#,
        )
        .unwrap();
        assert_eq!(manifest(temp.path(), "app"), expected);
    }

    #[test]
    fn loaded_macros_declare_targets_in_the_calling_package() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "tools/macros.star",
            "load(\"./names.star\", \"lib_name\")\ndef crate(name):\n    rust_library(name = lib_name(name), srcs = [package_name() + \"/*.rs\"])\n",
        );
        write(
            temp.path(),
            "tools/names.star",
            "def lib_name(name):\n    return name + \"_lib\"\n",
        );
        write(
            temp.path(),
            "a/b/struo.star",
            "load(\"tools/macros.star\", \"crate\")\ncrate(\"core\")\n",
        );
        let manifest = manifest(temp.path(), "a/b");
        let target = &manifest["target"][0];
        assert_eq!(target["name"].as_str(), Some("core_lib"));
        assert_eq!(target["kind"].as_str(), Some("rust_library"));
        assert_eq!(target["srcs"][0].as_str(), Some("a/b/*.rs"));
    }

    #[test]
    fn rule_modules_are_loaded_as_their_kinds() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "rules/defs.star",
            "def _impl(ctx):\n    return {}\ncopy_file = target_kind(impl = _impl)\nrenamed = target_kind(kind = \"stamped_file\", impl = _impl)\ndef helper():\n    pass\n",
        );
        write(
            temp.path(),
            "pkg/struo.star",
            "load(\"../rules/defs.star\", \"copy_file\", stamp = \"renamed\")\ncopy_file(name = \"a\")\nstamp(name = \"b\")\n",
        );
        let manifest = manifest(temp.path(), "pkg");
        let kinds = manifest["target"]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| target["kind"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(kinds, ["copy_file", "stamped_file"]);
        assert_eq!(
            loaded_rule_modules(temp.path(), None).unwrap(),
            BTreeSet::from(["rules/defs.star".to_owned()])
        );
        write(
            temp.path(),
            "pkg/struo.star",
            "load(\"rules/defs.star\", \"helper\")\n",
        );
        assert!(error(temp.path()).contains("helper"));
    }

    #[test]
    fn root_settings_write_their_tables_and_packages_cannot_set_them() {
        let temp = tempfile::tempdir().unwrap();
        write(
            temp.path(),
            "struo.star",
            r#"
workspace(projects = [".", "apps/*"], configuration = {"tokens": ["release"]})
modules(paths = ["rules/*.star"])
toolchain(name = "cc", family = "example", facts = "toolchains/cc.json", default = True)
secret_provider(name = "team", kind = "onepassword", settings = {"vault": "ci"})
infrastructure(name = "remote", kind = "reapi", url = "grpcs://cache.example.com")
use_infrastructure(cache = {"provider": "remote"})
"#,
        );
        let expected: toml::Table = toml::from_str(
            r#"
[workspace]
projects = [".", "apps/*"]
configuration = { tokens = ["release"] }
[modules]
paths = ["rules/*.star"]
[toolchains.cc]
family = "example"
facts = "toolchains/cc.json"
default = true
[secret_providers.team]
kind = "onepassword"
settings = { vault = "ci" }
[infrastructures.remote]
kind = "reapi"
url = "grpcs://cache.example.com"
[infrastructure.cache]
provider = "remote"
"#,
        )
        .unwrap();
        assert_eq!(manifest(temp.path(), ""), expected);
        write(temp.path(), "pkg/struo.star", "toolchain(name = \"cc\")\n");
        assert!(error(temp.path()).contains("outside directory(...)"));
    }

    #[test]
    fn glob_exclude_lists_the_remaining_files_and_loading_notices_new_ones() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "struo.star", "");
        for file in ["src/a.rs", "src/b.rs", "src/b_test.rs", "src/[x].rs"] {
            write(temp.path(), &format!("pkg/{file}"), "");
        }
        write(
            temp.path(),
            "pkg/struo.star",
            "c_library(name = \"lib\", srcs = glob([\"src/*.rs\"], exclude = [\"src/*_test.rs\"]))\n",
        );
        let mut loading = LoadingInputs::default();
        let manifests = read_manifests(temp.path(), &mut loading).unwrap().unwrap();
        let manifest: toml::Table = toml::from_str(&manifests["pkg"]).unwrap();
        assert_eq!(
            manifest["target"][0]["srcs"],
            toml::Value::Array(vec![
                "src/[[]x[]].rs".into(),
                "src/a.rs".into(),
                "src/b.rs".into(),
            ])
        );
        loading.validate_current().unwrap();
        write(temp.path(), "pkg/src/c.rs", "");
        assert!(loading.validate_current().is_err());
    }

    #[test]
    fn invalid_files_name_the_problem() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            (
                "load(\"//tools:defs.bzl\", \"x\")\n",
                "load(\"tools/defs.bzl\"",
            ),
            (
                "load(\"../../x.star\", \"x\")\n",
                "leaves the workspace root",
            ),
            ("rust_library(srcs = [])\n", "needs a `name`"),
            ("rust_library(\"positional\")\n", "positional"),
            ("load(\"pkg/loop.star\", \"x\")\n", "load cycle"),
            ("load(\"pkg/top.star\", \"x\")\n", "not at the top level"),
        ];
        write(
            temp.path(),
            "pkg/loop.star",
            "load(\"./loop.star\", \"x\")\nx = 1\n",
        );
        write(
            temp.path(),
            "pkg/top.star",
            "rust_library(name = \"x\")\nx = 1\n",
        );
        for (source, expected) in cases {
            write(temp.path(), "pkg/struo.star", source);
            let message = error(temp.path());
            assert!(message.contains(expected), "{source}: {message}");
        }
    }
}
