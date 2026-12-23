//! Structural edits of `struo.star` files. An edit changes the manifest a
//! file evaluates to; the file is then rewritten by changing only the
//! arguments whose values changed, so `glob()`, `select()`, and variables in
//! untouched arguments survive. Every rewrite is evaluated again and must
//! declare exactly the edited manifest.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use starlark::syntax::ast::{ArgumentP, AstLiteral, AstStmt, Expr, Stmt};
use starlark::syntax::AstModule;

use super::environment::{is_reserved, ROOT_SETTINGS};
use super::render::{call, directory_block, indent, is_identifier, literal, target_values};
use super::{exported_kinds, parse, read_manifests_overlay, resolve_load};
use crate::error::{Error, Result};
use crate::graph::Diagnostic;
use crate::manifest_editor::{apply_operations_with_schemas, EditOperation, TargetUpdate};
use crate::TargetKindSchema;
use crate::STARLARK_BUILD_FILE_NAME;

/// The root `struo.star` opened for a structural edit of one directory's
/// targets, or of the workspace's settings and root targets.
///
/// Edit the TOML document [`EditableManifest::as_toml`] returns, then pass
/// the result to [`EditableManifest::update`] for the file contents to write
/// to [`EditableManifest::path`].
pub struct EditableManifest {
    pub(super) root: PathBuf,
    package: String,
    /// The file the edit writes.
    pub path: PathBuf,
    /// The file's current contents, empty when it does not exist.
    pub source: String,
}

impl EditableManifest {
    /// Opens what the root `struo.star` declares in `package`, a directory
    /// that is empty for the root itself.
    pub fn open(root: &Path, package: &str) -> Result<Self> {
        let package = package
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect::<Vec<_>>()
            .join("/");
        let path = root.join(STARLARK_BUILD_FILE_NAME);
        let source = match std::fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(source) => {
                return Err(Error::Read {
                    path: path.display().to_string(),
                    source,
                })
            }
        };
        Ok(Self {
            root: root.to_path_buf(),
            package,
            path,
            source,
        })
    }

    /// The same file, opened for `package`.
    pub(super) fn in_package(self, package: &str) -> Self {
        Self {
            package: package.to_owned(),
            ..self
        }
    }

    /// What the directory declares, as a TOML document.
    pub fn as_toml(&self) -> Result<String> {
        Ok(read_manifests_overlay(&self.root, &self.source)?
            .remove(&self.package)
            .unwrap_or_default())
    }

    /// The file contents that declare `updated`, a TOML document.
    pub fn update(&self, updated: &str) -> std::result::Result<String, Vec<Diagnostic>> {
        rewrite(&self.root, &self.package, &self.source, updated, &[])
    }

    /// The file contents after `operations`. A target the operations rename
    /// keeps its call, so only its changed arguments are rewritten.
    pub fn apply(
        &self,
        operations: &[EditOperation],
        schemas: &[TargetKindSchema],
    ) -> std::result::Result<String, Vec<Diagnostic>> {
        let updated = apply_operations_with_schemas(
            &self
                .as_toml()
                .map_err(|error| vec![Diagnostic::new("starlark_eval_error", error.to_string())])?,
            operations,
            schemas,
        )?;
        let mut renames: Vec<(String, String)> = Vec::new();
        for operation in operations {
            if let EditOperation::Update {
                target_name,
                set: TargetUpdate {
                    name: Some(name), ..
                },
            } = operation
            {
                match renames.iter_mut().find(|(_, to)| to == target_name) {
                    Some((_, to)) => to.clone_from(name),
                    None => renames.push((target_name.clone(), name.clone())),
                }
            }
        }
        rewrite(&self.root, &self.package, &self.source, &updated, &renames)
    }
}

/// The statements that declare one directory's targets.
struct Scope {
    /// The file's top level, or the body of the function that the
    /// directory's `directory(...)` call names.
    statements: Vec<AstStmt>,
    /// How deep the statements are indented.
    depth: usize,
    /// The spans of the function and of the call that names it.
    wrapper: Vec<(usize, usize)>,
}

pub(super) fn flatten(statement: &AstStmt) -> Vec<AstStmt> {
    match &statement.node {
        Stmt::Statements(statements) => statements.iter().flat_map(flatten).collect(),
        _ => vec![statement.clone()],
    }
}

pub(super) fn span(source: &str, statement: &AstStmt) -> (usize, usize) {
    let offset = |position: starlark::codemap::Pos| (position.get() as usize).min(source.len());
    let begin = offset(statement.span.begin());
    let end = offset(statement.span.end());
    (begin, begin + source[begin..end].trim_end().len())
}

/// Where `package` declares its targets directly, or `None` when it does not
/// exist yet or a macro or a loaded function declares them.
fn scope(source: &str, ast: &AstModule, package: &str) -> Option<Scope> {
    let statements = flatten(ast.statement());
    if package.is_empty() {
        return Some(Scope {
            statements,
            depth: 0,
            wrapper: Vec::new(),
        });
    }
    let calls = statements
        .iter()
        .filter_map(|statement| Some((statement, directory_call(statement)?)))
        .collect::<Vec<_>>();
    let (call, (_, function)) = calls.iter().find(|(_, (path, _))| path == package)?;
    if calls
        .iter()
        .filter(|(_, (_, name))| name == function)
        .count()
        != 1
    {
        return None;
    }
    let (definition, body) = statements
        .iter()
        .find_map(|statement| match &statement.node {
            Stmt::Def(def) if def.name.node.ident == *function && def.params.is_empty() => {
                Some((statement, flatten(&def.body)))
            }
            _ => None,
        })?;
    Some(Scope {
        statements: body,
        depth: 1,
        wrapper: vec![span(source, definition), span(source, call)],
    })
}

/// Where a new `directory` for `package` goes so that directories stay in path
/// order, and whether it precedes what is there. Two branches that each add
/// one then rarely touch the same lines, as they would at the end of the file.
fn directory_position(source: &str, ast: &AstModule, package: &str) -> Option<(usize, bool)> {
    let statements = flatten(ast.statement());
    let directories = statements
        .iter()
        .enumerate()
        .filter_map(|(index, statement)| Some((index, directory_call(statement)?)))
        .collect::<Vec<_>>();
    let Some((index, (_, function))) = directories
        .iter()
        .find(|(_, (path, _))| path.as_str() > package)
    else {
        let (_, end) = span(source, &statements[directories.last()?.0]);
        let line = source[end..].find('\n').unwrap_or(source.len() - end);
        return Some((end + line, false));
    };
    let first = index
        .checked_sub(1)
        .filter(|previous| {
            matches!(&statements[*previous].node, Stmt::Def(def) if def.name.node.ident == *function)
        })
        .unwrap_or(*index);
    let mut at = span(source, &statements[first]).0;
    while let Some(line) = source[..at].strip_suffix('\n') {
        let begin = line.rfind('\n').map_or(0, |newline| newline + 1);
        if !line[begin..].starts_with('#') {
            break;
        }
        at = begin;
    }
    Some((at, true))
}

/// The path and function of `directory("path", function)`.
pub(super) fn directory_call(statement: &AstStmt) -> Option<(String, String)> {
    let Stmt::Expression(expression) = &statement.node else {
        return None;
    };
    let Expr::Call(function, arguments) = &expression.node else {
        return None;
    };
    if !matches!(&function.node, Expr::Identifier(name) if name.node.ident == "directory") {
        return None;
    }
    match arguments.args.as_slice() {
        [path, declare] => match (&path.node, &declare.node) {
            (ArgumentP::Positional(path), ArgumentP::Positional(declare)) => {
                match (&path.node, &declare.node) {
                    (Expr::Literal(AstLiteral::String(path)), Expr::Identifier(declare)) => {
                        Some((path.node.clone(), declare.node.ident.clone()))
                    }
                    _ => None,
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// One call a manifest needs: a target or a workspace setting.
#[derive(PartialEq)]
struct Entry {
    /// The function that declares it, when this file can call one.
    function: Option<String>,
    values: Vec<(String, toml::Value)>,
}

/// A top-level call in the file and its keyword arguments.
struct Site {
    begin: usize,
    end: usize,
    function: String,
    args: Vec<Arg>,
    starred: bool,
}

struct Arg {
    name: String,
    begin: usize,
    end: usize,
    value_begin: usize,
    value_end: usize,
}

type Edit = (usize, usize, String);

/// The first changed setting that only an edit by hand can change.
fn unsupported_change<'a>(before: &'a toml::Table, after: &'a toml::Table) -> Option<&'a str> {
    before
        .keys()
        .chain(after.keys())
        .map(String::as_str)
        .find(|key| {
            let structural = matches!(*key, "target" | "trigger")
                || ROOT_SETTINGS.iter().any(|(_, table, _)| table == key);
            !structural && before.get(*key) != after.get(*key)
        })
}

/// Declares `calls` in a new `directory` block, placed in path order. Returns
/// what still has to go at the end of the file.
fn add_directory(
    source: &str,
    ast: &AstModule,
    package: &str,
    calls: Vec<String>,
    edits: &mut Vec<Edit>,
) -> Vec<String> {
    if calls.is_empty() {
        return calls;
    }
    let block = directory_block(source, package, &calls.join("\n"));
    match directory_position(source, ast, package) {
        Some((at, true)) => edits.push((at, at, format!("{}\n\n", block.trim_end()))),
        Some((at, false)) => edits.push((at, at, format!("\n\n{}", block.trim_end()))),
        None => return vec![block],
    }
    Vec::new()
}

fn indirect(key: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::new(
        "declared_indirectly",
        format!("{key} is declared through a macro, a loop, or `**kwargs` in {STARLARK_BUILD_FILE_NAME}, so the edit cannot rewrite it"),
    )
    .with_repair(format!(
        "change the call that declares it in {STARLARK_BUILD_FILE_NAME}, or the .star file that defines the macro"
    ))]
}

fn rewrite(
    root: &Path,
    package: &str,
    source: &str,
    updated: &str,
    renames: &[(String, String)],
) -> std::result::Result<String, Vec<Diagnostic>> {
    let fail = |code: &str, message: String| vec![Diagnostic::new(code, message)];
    let display = STARLARK_BUILD_FILE_NAME;
    let mut others = evaluate(root, source).map_err(|e| fail("starlark_eval_error", e))?;
    let before = others.remove(package).unwrap_or_default();
    let after: toml::Table =
        toml::from_str(updated).map_err(|e| fail("toml_parse_error", e.to_string()))?;
    if normalized(&before) == normalized(&after) {
        return Ok(source.to_owned());
    }
    if let Some(key) = unsupported_change(&before, &after) {
        return Err(fail(
            "starlark_edit_unsupported",
            format!("`{key}` in {display} cannot be edited structurally; change the file directly"),
        ));
    }
    let settings = if package.is_empty() {
        Some(&after)
    } else {
        others.get("")
    };
    let source = &load_registered_kinds(root, source, settings, &after)
        .map_err(|e| fail("starlark_edit_unsupported", e.to_string()))?;
    let ast =
        parse(display, source.clone()).map_err(|e| fail("starlark_parse_error", e.to_string()))?;
    let kinds = loaded_kinds(root, display, &ast);
    let invalid = |message: String| fail("starlark_edit_unsupported", message);
    let old = entries(&before, &kinds).map_err(invalid)?;
    let new = entries(&after, &kinds).map_err(invalid)?;
    let scope = scope(source, &ast, package);
    let depth = scope.as_ref().map_or(0, |scope| scope.depth);
    let sites = scope
        .as_ref()
        .map_or_default(|scope| call_sites(source, &scope.statements, &kinds));

    let moved = renamed_keys(renames, &old, &new);

    let mut edits: Vec<Edit> = Vec::new();
    let mut removed = Vec::new();
    let mut appended = Vec::new();
    for (key, _) in old
        .iter()
        .filter(|(key, _)| !new.iter().any(|(k, _)| k == key) && !moved.contains_key(key))
    {
        let site = sites.get(key).ok_or_else(|| indirect(key))?;
        removed.push(site.begin);
    }
    for (key, entry) in &new {
        let source_key = moved
            .iter()
            .find(|(_, to)| *to == key)
            .map_or(key.as_str(), |(from, _)| from.as_str());
        let Some((_, previous)) = old.iter().find(|(k, _)| k == source_key) else {
            appended.push(render_call(key, entry).map_err(invalid)?);
            continue;
        };
        if previous == entry {
            continue;
        }
        let site = sites.get(source_key).ok_or_else(|| indirect(source_key))?;
        if site.starred {
            return Err(indirect(key));
        }
        match change(source, site, previous, entry, depth) {
            Some(changes) => edits.extend(changes),
            None => edits.push((
                site.begin,
                site.end,
                indent(&render_call(key, entry).map_err(invalid)?, depth)
                    .trim()
                    .to_owned(),
            )),
        }
    }

    if before.get("trigger") != after.get("trigger") {
        trigger_edits(source, &ast, &before, &after, &mut edits, &mut appended)
            .map_err(invalid)?
            .then_some(())
            .ok_or_else(|| indirect("a trigger"))?;
    }

    let appended = match scope {
        Some(scope) => place(source, &scope, &removed, appended, &mut edits),
        None => add_directory(source, &ast, package, appended, &mut edits),
    };
    let result = splice(source, edits, appended).ok_or_else(|| {
        fail(
            "starlark_edit_conflict",
            format!("the edit touches overlapping parts of {display}; change it directly"),
        )
    })?;

    let mut rewritten = evaluate(root, &result).map_err(|e| fail("starlark_eval_error", e))?;
    let declared = rewritten.remove(package).unwrap_or_default();
    if normalized(&declared) != normalized(&after) || rewritten != others {
        return Err(fail(
            "starlark_edit_unverified",
            format!("rewriting {display} would not declare exactly the edited manifest; change the file directly"),
        ));
    }
    Ok(result)
}

/// `source` with a `load` for each kind that `manifest` uses and only
/// `modules(paths = [...])` registers, so the file can call it.
fn load_registered_kinds(
    root: &Path,
    source: &str,
    settings: Option<&toml::Table>,
    manifest: &toml::Table,
) -> Result<String> {
    let loaded = loaded_kinds(
        root,
        STARLARK_BUILD_FILE_NAME,
        &parse(STARLARK_BUILD_FILE_NAME, source.to_owned())?,
    );
    let missing = manifest
        .get("target")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|target| target.get("kind")?.as_str())
        .filter(|kind| !loaded.values().any(|known| known == kind) && !built_in_declarer(kind))
        .collect::<BTreeSet<_>>();
    let Some(settings) = settings.filter(|_| !missing.is_empty()) else {
        return Ok(source.to_owned());
    };
    let registered = module_kinds(root, settings)?;
    let mut loads = String::new();
    for (file, symbol) in missing.iter().filter_map(|kind| registered.get(*kind)) {
        let _ = writeln!(loads, "load(\"{file}\", \"{symbol}\")");
    }
    if !loads.is_empty() && !source.is_empty() && !source.starts_with("load(") {
        loads.push('\n');
    }
    Ok(loads + source)
}

/// The entry keys of the targets `renames` renamed, from old to new.
fn renamed_keys(
    renames: &[(String, String)],
    old: &[(String, Entry)],
    new: &[(String, Entry)],
) -> BTreeMap<String, String> {
    let has = |entries: &[(String, Entry)], key: &str| entries.iter().any(|(k, _)| k == key);
    renames
        .iter()
        .map(|(from, to)| (format!("target `{from}`"), format!("target `{to}`")))
        .filter(|(from, to)| has(old, from) && !has(new, from) && has(new, to) && !has(old, to))
        .collect()
}

/// The edits that turn `site` from declaring `old` into declaring `new`,
/// or `None` when the whole call has to be written again.
fn change(source: &str, site: &Site, old: &Entry, new: &Entry, depth: usize) -> Option<Vec<Edit>> {
    if new.function.as_deref() != Some(site.function.as_str())
        || site.args.iter().any(|arg| arg.name == "attrs")
    {
        return None;
    }
    let previous = old
        .values
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect::<BTreeMap<_, _>>();
    let mut edits = Vec::new();
    let mut added = Vec::new();
    for (key, value) in &new.values {
        if previous.get(key.as_str()) == Some(&value) {
            continue;
        }
        match site.args.iter().find(|arg| &arg.name == key) {
            Some(arg) => edits.push((arg.value_begin, arg.value_end, literal(value, depth + 1))),
            None => added.push(format!("{key} = {}", literal(value, depth + 1))),
        }
    }
    let removed = previous
        .keys()
        .filter(|key| !new.values.iter().any(|(k, _)| k == *key))
        .map(|key| site.args.iter().position(|arg| arg.name == *key))
        .collect::<Option<Vec<_>>>()?;
    let mut deletions = Vec::new();
    for &index in &removed {
        let arg = &site.args[index];
        if let Some(next) = site.args.get(index + 1) {
            deletions.push((arg.begin, next.begin));
        } else {
            let kept = site.args[..index]
                .iter()
                .enumerate()
                .rev()
                .find(|(i, _)| !removed.contains(i))?;
            deletions.push((kept.1.end, arg.end));
        }
    }
    deletions.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (begin, end) in deletions {
        match merged.last_mut() {
            Some(last) if begin <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((begin, end)),
        }
    }
    if edits
        .iter()
        .any(|(begin, end, _)| merged.iter().any(|(b, e)| begin < e && b < end))
    {
        return None;
    }
    edits.extend(
        merged
            .into_iter()
            .map(|(begin, end)| (begin, end, String::new())),
    );
    if !added.is_empty() {
        let last = site.args.last()?;
        let rest = &source[last.end..site.end];
        let trimmed = rest.trim_start();
        let comma = trimmed.starts_with(',');
        let at = if comma {
            last.end + (rest.len() - trimmed.len()) + 1
        } else {
            last.end
        };
        let separator = if comma { "" } else { "," };
        let text = if source[site.begin..site.end].contains('\n') {
            let indent = indentation(source, site.args[0].begin);
            let mut text = separator.to_owned();
            for argument in &added {
                let _ = write!(text, "\n{indent}{argument},");
            }
            text
        } else {
            format!("{separator} {}", added.join(", "))
        };
        edits.push((at, at, text));
    }
    Some(edits)
}

/// Turns removed and added calls of `scope` into edits, and returns the calls
/// that go at the end of the file.
fn place(
    source: &str,
    scope: &Scope,
    removed: &[usize],
    appended: Vec<String>,
    edits: &mut Vec<Edit>,
) -> Vec<String> {
    let spans = scope
        .statements
        .iter()
        .map(|statement| span(source, statement))
        .collect::<Vec<_>>();
    if scope.depth == 0 {
        edits.extend(removed.iter().filter_map(|begin| {
            let (_, end) = spans.iter().find(|(b, _)| b == begin)?;
            Some((*begin, through_whitespace(source, *end), String::new()))
        }));
        return appended;
    }
    let added = appended.iter().fold(String::new(), |added, call| {
        added + "\n\n" + indent(call, scope.depth).trim_end()
    });
    let last = spans
        .iter()
        .rposition(|(begin, _)| !removed.contains(begin));
    let end = spans.last().map_or(0, |(_, end)| *end);
    match last {
        Some(last) => {
            for (index, (begin, _)) in spans[..last].iter().enumerate() {
                if removed.contains(begin) {
                    edits.push((*begin, spans[index + 1].0, String::new()));
                }
            }
            if spans[last].1 < end || !added.is_empty() {
                edits.push((spans[last].1, end, added));
            }
        }
        None if added.is_empty() => edits.extend(
            scope
                .wrapper
                .iter()
                .map(|(begin, end)| (*begin, through_whitespace(source, *end), String::new())),
        ),
        None => edits.push((spans[0].0, end, added.trim_start().to_owned())),
    }
    Vec::new()
}

/// `source` with `edits` applied and `appended` calls added at the end, or
/// `None` when two edits overlap.
fn splice(source: &str, mut edits: Vec<Edit>, appended: Vec<String>) -> Option<String> {
    edits.sort_by_key(|(begin, end, _)| std::cmp::Reverse((*begin, *end)));
    let mut result = source.to_owned();
    let mut limit = usize::MAX;
    for (begin, end, text) in edits {
        if end > limit {
            return None;
        }
        result.replace_range(begin..end, &text);
        limit = begin;
    }
    let mut result = result.trim_end().to_owned();
    for call in appended {
        if !result.is_empty() {
            result.push_str("\n\n");
        }
        result.push_str(call.trim_end());
    }
    if !result.is_empty() {
        result.push('\n');
    }
    Some(result)
}

/// Rewrites every top-level `trigger(...)` call to declare `after`'s
/// triggers in order. `Ok(false)` when some trigger is declared indirectly.
fn trigger_edits(
    source: &str,
    ast: &AstModule,
    before: &toml::Table,
    after: &toml::Table,
    edits: &mut Vec<Edit>,
    appended: &mut Vec<String>,
) -> std::result::Result<bool, String> {
    let triggers = |manifest: &toml::Table| -> std::result::Result<Vec<String>, String> {
        manifest
            .get("trigger")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .map(|trigger| {
                let fields = trigger.as_table().ok_or("every trigger must be a table")?;
                render_call(
                    "a trigger",
                    &Entry {
                        function: Some("trigger".to_owned()),
                        values: fields
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect(),
                    },
                )
            })
            .collect()
    };
    let existing = trigger_sites(source, ast);
    if existing.len() != triggers(before)?.len() {
        return Ok(false);
    }
    let rendered = triggers(after)?;
    let mut sites = existing.into_iter();
    match sites.next() {
        Some((begin, end)) if !rendered.is_empty() => {
            edits.push((begin, end, rendered.join("\n").trim_end().to_owned()));
        }
        Some((begin, end)) => {
            edits.push((begin, through_whitespace(source, end), String::new()));
        }
        None => appended.extend(rendered),
    }
    for (begin, end) in sites {
        edits.push((begin, through_whitespace(source, end), String::new()));
    }
    Ok(true)
}

fn through_whitespace(source: &str, mut end: usize) -> usize {
    while let Some(next) = source[end..].chars().next().filter(|c| c.is_whitespace()) {
        end += next.len_utf8();
    }
    end
}

/// The spans of the top-level `trigger(...)` calls without `*args`.
fn trigger_sites(source: &str, ast: &AstModule) -> Vec<(usize, usize)> {
    let statements = match &ast.statement().node {
        Stmt::Statements(statements) => statements.iter().collect::<Vec<_>>(),
        _ => vec![ast.statement()],
    };
    statements
        .into_iter()
        .filter(|statement| {
            let Stmt::Expression(expression) = &statement.node else {
                return false;
            };
            let Expr::Call(function, arguments) = &expression.node else {
                return false;
            };
            matches!(&function.node, Expr::Identifier(f) if f.node.ident == "trigger")
                && arguments
                    .args
                    .iter()
                    .all(|argument| matches!(argument.node, ArgumentP::Named(..)))
        })
        .map(|statement| {
            (
                (statement.span.begin().get() as usize).min(source.len()),
                (statement.span.end().get() as usize).min(source.len()),
            )
        })
        .collect()
}

fn indentation(source: &str, position: usize) -> &str {
    let start = source[..position].rfind('\n').map_or(0, |index| index + 1);
    let prefix = &source[start..position];
    if prefix.chars().all(|c| c == ' ' || c == '\t') {
        prefix
    } else {
        "    "
    }
}

fn render_call(key: &str, entry: &Entry) -> std::result::Result<String, String> {
    let function = entry.function.as_deref().ok_or_else(|| {
        format!("{key} has a target kind this struo.star does not load; load the .star file that defines it first")
    })?;
    let arguments = entry
        .values
        .iter()
        .map(|(name, value)| {
            if is_identifier(name) {
                Ok((name.clone(), literal(value, 1)))
            } else {
                Err(format!(
                    "`{name}` in {key} is not a Starlark keyword argument name"
                ))
            }
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(call(function, &arguments))
}

/// What `source` declares, by directory.
pub(super) fn evaluate(
    root: &Path,
    source: &str,
) -> std::result::Result<BTreeMap<String, toml::Table>, String> {
    read_manifests_overlay(root, source)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|(package, manifest)| {
            let manifest = toml::from_str(&manifest).map_err(|error| error.to_string())?;
            Ok((package, manifest))
        })
        .collect()
}

/// The manifest with targets ordered by name and empty `attrs` dropped, so
/// two declarations of the same targets compare equal.
fn normalized(manifest: &toml::Table) -> toml::Table {
    let mut manifest = manifest.clone();
    if let Some(targets) = manifest
        .get_mut("target")
        .and_then(toml::Value::as_array_mut)
    {
        for target in targets.iter_mut() {
            if let Some(target) = target.as_table_mut() {
                if target
                    .get("attrs")
                    .and_then(toml::Value::as_table)
                    .is_some_and(toml::Table::is_empty)
                {
                    target.remove("attrs");
                }
            }
        }
        targets.sort_by_key(|target| {
            target
                .get("name")
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        });
    }
    manifest
}

/// Every target and setting in `manifest`, keyed by how a message names it.
fn entries(
    manifest: &toml::Table,
    kinds: &BTreeMap<String, String>,
) -> std::result::Result<Vec<(String, Entry)>, String> {
    let mut entries = Vec::new();
    for target in manifest
        .get("target")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let target = target.as_table().ok_or("every target must be a table")?;
        let name = target
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or("every target needs a string `name`")?;
        let kind = target
            .get("kind")
            .and_then(toml::Value::as_str)
            .ok_or("every target needs a string `kind`")?;
        let function = kinds
            .iter()
            .find(|(_, loaded)| *loaded == kind)
            .map(|(symbol, _)| symbol.clone())
            .or_else(|| built_in_declarer(kind).then(|| kind.to_owned()));
        entries.push((
            format!("target `{name}`"),
            Entry {
                function,
                values: target_values(target)?,
            },
        ));
    }
    for (function, table, keyed) in ROOT_SETTINGS {
        let Some(value) = manifest.get(table) else {
            continue;
        };
        let fields = value
            .as_table()
            .ok_or_else(|| format!("`{table}` must be a table"))?;
        let pairs = |fields: &toml::Table| {
            fields
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<Vec<_>>()
        };
        if keyed {
            for (name, entry) in fields {
                let entry = entry
                    .as_table()
                    .ok_or_else(|| format!("`{table}.{name}` must be a table"))?;
                let mut values = vec![("name".to_owned(), toml::Value::from(name.as_str()))];
                values.extend(pairs(entry));
                entries.push((
                    format!("`{function}(name = \"{name}\")`"),
                    Entry {
                        function: Some(function.to_owned()),
                        values,
                    },
                ));
            }
        } else {
            entries.push((
                format!("`{function}(...)`"),
                Entry {
                    function: Some(function.to_owned()),
                    values: pairs(fields),
                },
            ));
        }
    }
    Ok(entries)
}

fn built_in_declarer(name: &str) -> bool {
    is_identifier(name)
        && !is_reserved(name)
        && crate::modules::built_in_target_kind_names().any(|kind| kind == name)
}

/// The target kinds this file loads, by the local name it calls them.
pub(super) fn loaded_kinds(
    root: &Path,
    display: &str,
    ast: &AstModule,
) -> BTreeMap<String, String> {
    let mut kinds = BTreeMap::new();
    for load in ast.loads() {
        let Ok(file) = resolve_load(display, load.module_id) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(root.join(&file)) else {
            continue;
        };
        let Ok(module) = parse(&file, text) else {
            continue;
        };
        let exported = exported_kinds(&module);
        for (local, their) in &load.symbols {
            if let Some(kind) = exported.get(*their) {
                kinds.insert((*local).to_owned(), kind.clone());
            }
        }
    }
    kinds
}

/// The calls among `statements` that declare one target or setting directly,
/// keyed like [`entries`].
fn call_sites(
    source: &str,
    statements: &[AstStmt],
    kinds: &BTreeMap<String, String>,
) -> BTreeMap<String, Site> {
    let offset = |position: starlark::codemap::Pos| (position.get() as usize).min(source.len());
    let mut sites = BTreeMap::new();
    for statement in statements {
        let Stmt::Expression(expression) = &statement.node else {
            continue;
        };
        let Expr::Call(function, arguments) = &expression.node else {
            continue;
        };
        let Expr::Identifier(function) = &function.node else {
            continue;
        };
        let function = function.node.ident.clone();
        let mut args = Vec::new();
        let mut starred = false;
        let mut name = None;
        for argument in &arguments.args {
            match &argument.node {
                ArgumentP::Named(key, value) => {
                    if key.node == "name" {
                        if let Expr::Literal(AstLiteral::String(literal)) = &value.node {
                            name = Some(literal.node.clone());
                        }
                    }
                    args.push(Arg {
                        name: key.node.clone(),
                        begin: offset(argument.span.begin()),
                        end: offset(argument.span.end()),
                        value_begin: offset(value.span.begin()),
                        value_end: offset(value.span.end()),
                    });
                }
                _ => starred = true,
            }
        }
        let key = if let Some((_, _, keyed)) = ROOT_SETTINGS.iter().find(|(f, ..)| *f == function) {
            if *keyed {
                let Some(name) = name else { continue };
                format!("`{function}(name = \"{name}\")`")
            } else {
                format!("`{function}(...)`")
            }
        } else if kinds.contains_key(&function) || built_in_declarer(&function) {
            let Some(name) = name else { continue };
            format!("target `{name}`")
        } else {
            continue;
        };
        sites.insert(
            key,
            Site {
                begin: span(source, statement).0,
                end: span(source, statement).1,
                function,
                args,
                starred,
            },
        );
    }
    sites
}

/// The target kinds that files matching `modules(paths)` define, as `kind -> (file, symbol)`.
fn module_kinds(root: &Path, settings: &toml::Table) -> Result<BTreeMap<String, (String, String)>> {
    let paths = settings
        .get("modules")
        .and_then(|modules| modules.get("paths")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str);
    let mut kinds = BTreeMap::new();
    for pattern in paths {
        let pattern = root.join(pattern);
        for path in glob::glob(&pattern.to_string_lossy())
            .into_iter()
            .flatten()
            .flatten()
        {
            let file = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let source = std::fs::read_to_string(&path).map_err(|source| Error::Read {
                path: file.clone(),
                source,
            })?;
            for (symbol, kind) in exported_kinds(&parse(&file, source)?) {
                kinds.insert(kind, (file.clone(), symbol));
            }
        }
    }
    Ok(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest_editor::{apply_operations, EditOperation};

    fn write(root: &Path, path: &str, contents: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn edit(root: &Path, package: &str, operations: serde_json::Value) -> String {
        let operations: Vec<EditOperation> = serde_json::from_value(operations).unwrap();
        let manifest = EditableManifest::open(root, package).unwrap();
        let schemas = crate::graph::built_in_target_kind_schemas_result().unwrap();
        manifest.apply(&operations, &schemas).unwrap()
    }

    #[test]
    fn a_renamed_target_keeps_its_call_and_expressions() {
        let root = tempfile::tempdir().unwrap();
        let source = r#"SRCS = ["a.c"]

# Library a.
c_library(
    name = "a",
    srcs = SRCS,
    deps = select({"release": [], "default": []}),
)

c_library(name = "b", srcs = ["b.c"])
"#;
        write(root.path(), "struo.star", source);
        let updated = edit(
            root.path(),
            "",
            serde_json::json!([
                {"op": "update", "target_name": "a", "set": {"name": "core"}}
            ]),
        );
        assert_eq!(updated, source.replace("name = \"a\"", "name = \"core\""));
    }

    #[test]
    fn edits_rewrite_only_changed_arguments_and_keep_expressions() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "struo.star",
            r#"def lib():
    # The C library.
    c_library(
        name = "answer",
        srcs = glob(["*.c"]),
        hdrs = ["answer.h"],
        includes = ["."],
    )

    c_library(name = "old", srcs = ["old.c"])

directory("native/lib", lib)
"#,
        );
        let updated = edit(
            root.path(),
            "native/lib",
            serde_json::json!([
                {"op": "update", "target_name": "answer", "set": {"attrs": {"hdrs": ["answer.h", "extra.h"], "includes": ["."], "copts": ["-O2"]}}},
                {"op": "delete", "target_name": "old"},
                {"op": "create", "target": {"name": "more", "kind": "c_library", "srcs": ["more.c"]}}
            ]),
        );
        assert_eq!(
            updated,
            r#"def lib():
    # The C library.
    c_library(
        name = "answer",
        srcs = glob(["*.c"]),
        hdrs = ["answer.h", "extra.h"],
        includes = ["."],
        copts = ["-O2"],
    )

    c_library(
        name = "more",
        srcs = ["more.c"],
    )

directory("native/lib", lib)
"#
        );
    }

    #[test]
    fn packages_with_package_defaults_keep_them_through_edits() {
        let root = tempfile::tempdir().unwrap();
        let source = r#"package(default_visibility = ["private"])

c_library(name = "a", srcs = ["a.c"], visibility = ["public"])
"#;
        write(root.path(), "struo.star", source);
        let updated = edit(
            root.path(),
            "",
            serde_json::json!([
                {"op": "update", "target_name": "a", "set": {"srcs": ["a.c", "b.c"]}},
                {"op": "create", "target": {"name": "more", "kind": "c_library", "srcs": ["more.c"]}}
            ]),
        );
        assert_eq!(
            updated,
            r#"package(default_visibility = ["private"])

c_library(name = "a", srcs = ["a.c", "b.c"], visibility = ["public"])

c_library(
    name = "more",
    srcs = ["more.c"],
)
"#
        );
    }

    #[test]
    fn targets_declared_by_macros_are_refused_with_a_repair() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "defs.star",
            "def lib(name):\n    c_library(name = name, srcs = [name + \".c\"])\n",
        );
        write(
            root.path(),
            "struo.star",
            "load(\"defs.star\", \"lib\")\n\nlib(name = \"answer\")\n",
        );
        let operations: Vec<EditOperation> = serde_json::from_value(serde_json::json!([
            {"op": "delete", "target_name": "answer"}
        ]))
        .unwrap();
        let manifest = EditableManifest::open(root.path(), "").unwrap();
        let toml = apply_operations(&manifest.as_toml().unwrap(), &operations).unwrap();
        let diagnostics = manifest.update(&toml).unwrap_err();
        assert_eq!(diagnostics[0].code, "declared_indirectly");
    }

    #[test]
    fn a_new_directory_goes_in_path_order() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "struo.star",
            "def b():\n    filegroup(name = \"b\")\n\ndirectory(\"b\", b)\n\n# About d.\ndef d():\n    filegroup(name = \"d\")\n\ndirectory(\"d\", d)\n\nworkspace(\n    projects = [\".\"],\n)\n",
        );
        for package in ["c", "e"] {
            let updated = edit(
                root.path(),
                package,
                serde_json::json!([{"op": "create", "target": {"name": package, "kind": "filegroup"}}]),
            );
            write(root.path(), "struo.star", &updated);
        }
        let block = |name: &str| {
            format!("def {name}():\n    filegroup(\n        name = \"{name}\",\n    )\n\ndirectory(\"{name}\", {name})\n\n")
        };
        assert_eq!(
            std::fs::read_to_string(root.path().join("struo.star")).unwrap(),
            format!(
                "def b():\n    filegroup(name = \"b\")\n\ndirectory(\"b\", b)\n\n{}# About d.\ndef d():\n    filegroup(name = \"d\")\n\ndirectory(\"d\", d)\n\n{}workspace(\n    projects = [\".\"],\n)\n",
                block("c"),
                block("e"),
            )
        );
    }

    #[test]
    fn triggers_are_rewritten_in_order() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "struo.star",
            "workspace(exclude = [\"vendor\"])\n\ntrigger(id = \"a\", on = \"push\")\n\ntrigger(id = \"b\", on = \"push\")\n",
        );
        let manifest = EditableManifest::open(root.path(), "").unwrap();
        let mut toml: toml::Table = toml::from_str(&manifest.as_toml().unwrap()).unwrap();
        let triggers = toml["trigger"].as_array_mut().unwrap();
        triggers.remove(0);
        triggers.push(toml::Value::Table(toml::toml! { id = "c" }));
        let updated = manifest.update(&toml::to_string(&toml).unwrap()).unwrap();
        assert_eq!(
            updated,
            "workspace(exclude = [\"vendor\"])\n\ntrigger(\n    id = \"b\",\n    on = \"push\",\n)\n\ntrigger(\n    id = \"c\",\n)\n"
        );
    }

    #[test]
    fn root_settings_are_rewritten_in_place() {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "struo.star",
            "workspace(exclude = [\"vendor\"])\ninfrastructure(name = \"remote\", kind = \"reapi\", url = \"grpcs://a.example.com\")\n",
        );
        let manifest = EditableManifest::open(root.path(), "./").unwrap();
        let mut toml: toml::Table = toml::from_str(&manifest.as_toml().unwrap()).unwrap();
        toml["infrastructures"]["remote"]["url"] = "grpcs://b.example.com".into();
        let updated = manifest.update(&toml::to_string(&toml).unwrap()).unwrap();
        assert_eq!(
            updated,
            "workspace(exclude = [\"vendor\"])\ninfrastructure(name = \"remote\", kind = \"reapi\", url = \"grpcs://b.example.com\")\n"
        );
    }
}
