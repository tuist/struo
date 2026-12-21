use std::{
    collections::BTreeSet,
    env, fs, io,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use starlark_syntax::syntax;
use starlark_syntax::syntax::ast::{AssignTarget, AstExpr, AstLiteral, Expr, Stmt};
use starlark_syntax::syntax::{AstModule, Dialect};

#[path = "src/modules/export_definitions.rs"]
mod export_definitions;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/modules/export_definitions.rs");
    println!("cargo:rustc-check-cfg=cfg(struo_embedded_prelude_exports)");
    println!("cargo:rustc-cfg=struo_embedded_prelude_exports");
    println!("cargo:rerun-if-env-changed=STRUO_PRECOMPUTED_SCHEMAS");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let destination = out.join("prelude-schemas.bin");
    if let Some(snapshot) = env::var_os("STRUO_PRECOMPUTED_SCHEMAS") {
        println!("cargo:rerun-if-changed={}", Path::new(&snapshot).display());
        fs::copy(snapshot, destination)?;
    } else {
        fs::write(destination, [])?;
    }

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set for build scripts"),
    );
    let prelude = manifest_dir.join("prelude");
    let root = prelude.canonicalize()?;
    let mut visited = BTreeSet::new();
    emit_rerun_if_changed(&prelude, &root, &mut visited)?;
    write_export_index(&root)?;
    write_prelude_index(&root)
}

type StringLists<'a> = Vec<(&'a str, Vec<&'a str>)>;

fn write_prelude_index(root: &Path) -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let empty = || fs::write(out.join("prelude_index.rs"), "None\n");
    let Ok(index) = fs::read_to_string(root.join("index.star")) else {
        return empty();
    };
    let digest = blake3::hash(index.as_bytes());
    let Ok(ast) = AstModule::parse("index.star", index, &Dialect::Standard) else {
        return empty();
    };
    // Computed indexes keep using the runtime evaluator.
    let Stmt::Statements(statements) = &ast.statement().node else {
        return empty();
    };
    if statements.len() != 3 {
        return empty();
    }
    let mut sources = None;
    let mut dependencies = None;
    let mut kinds = None;
    for statement in statements {
        let Stmt::Assign(assignment) = &statement.node else {
            return empty();
        };
        let AssignTarget::Identifier(name) = &assignment.lhs.node else {
            return empty();
        };
        if assignment.ty.is_some() {
            return empty();
        }
        match name.node.ident.as_str() {
            "PRELUDE_SOURCES" if sources.is_none() => sources = string_list(&assignment.rhs),
            "PRELUDE_DEPENDENCIES" if dependencies.is_none() => {
                dependencies = string_lists(&assignment.rhs);
            }
            "PRELUDE_TARGET_KINDS" if kinds.is_none() => kinds = string_lists(&assignment.rhs),
            // Read at run time; it does not change the composed prelude.
            "MANIFEST_HELPER_SOURCES" => {}
            _ => return empty(),
        }
    }
    let (Some(sources), Some(dependencies), Some(kinds)) = (sources, dependencies, kinds) else {
        return empty();
    };
    let mut files = BTreeSet::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.insert(entry.file_name());
        }
    }
    let mut composed = String::new();
    for source in &sources {
        if !files.contains(std::ffi::OsStr::new(source)) {
            return empty();
        }
        let Ok(bytes) = fs::read_to_string(root.join(source)) else {
            return empty();
        };
        composed.push_str(&bytes);
        composed.push('\n');
    }
    fs::write(out.join("prelude_source.star"), composed)?;
    let pairs = |lists: StringLists<'_>| {
        lists
            .iter()
            .map(|(key, values)| format!("({key:?}, &{values:?})"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    fs::write(
        out.join("prelude_index.rs"),
        format!(
            "Some(({:?}, &{sources:?}, &[{}], &[{}], include_str!(concat!(env!(\"OUT_DIR\"), \"/prelude_source.star\"))))\n",
            digest.as_bytes(),
            pairs(dependencies),
            pairs(kinds)
        ),
    )
}

fn string(expr: &AstExpr) -> Option<&str> {
    match &expr.node {
        Expr::Literal(AstLiteral::String(value)) => Some(value.node.as_str()),
        _ => None,
    }
}

fn string_list(expr: &AstExpr) -> Option<Vec<&str>> {
    let Expr::List(values) = &expr.node else {
        return None;
    };
    values.iter().map(string).collect()
}

fn string_lists(expr: &AstExpr) -> Option<StringLists<'_>> {
    let Expr::Dict(entries) = &expr.node else {
        return None;
    };
    let mut seen = BTreeSet::new();
    entries
        .iter()
        .map(|(key, value)| {
            let key = string(key)?;
            seen.insert(key).then_some((key, string_list(value)?))
        })
        .collect()
}

fn write_export_index(root: &Path) -> io::Result<()> {
    let mut paths = fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()?;
    paths.sort_by_key(fs::DirEntry::file_name);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let mut output = BufWriter::new(fs::File::create(out_dir.join("prelude_exports.rs"))?);
    let mut files = Vec::new();
    for entry in paths {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("star"))
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        let Ok(source) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Ok(found) = export_definitions::definitions(name, &source) {
            files.push((name.to_owned(), source, found));
        }
    }
    let mut pending: Vec<_> = files
        .iter()
        .flat_map(|(_, _, found)| &found.top_level_calls)
        .collect();
    let mut referenced: BTreeSet<_> = files
        .iter()
        .flat_map(|(_, _, found)| &found.top_level_references)
        .collect();
    let mut called = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if called.insert(name) {
            for body in files
                .iter()
                .flat_map(|(_, _, found)| &found.function_bodies)
            {
                if &body.name == name {
                    pending.extend(&body.calls);
                    referenced.extend(&body.references);
                }
            }
        }
    }
    writeln!(output, "&[")?;
    for (name, source, found) in &files {
        let digest = blake3::hash(source.as_bytes());
        let mut declarations = source.clone();
        for body in found.function_bodies.iter().rev() {
            if called.contains(&body.name) {
                continue;
            }
            if body.trivial_signature && !referenced.contains(&body.name) {
                declarations.replace_range(
                    body.declaration_start..body.range.end,
                    &format!("{} = None\n", body.name),
                );
            } else {
                declarations.replace_range(
                    body.range.clone(),
                    "fail(\"prelude function requires full evaluation\")\n",
                );
            }
        }
        fs::write(out_dir.join(format!("declarations-{name}")), declarations)?;
        writeln!(
            output,
            "    ({name:?}, {:?}, &{:?}, &{:?}, include_str!(concat!(env!(\"OUT_DIR\"), \"/declarations-{name}\"))),",
            digest.as_bytes(),
            found.exports.iter().collect::<Vec<_>>(),
            found.functions.iter().collect::<Vec<_>>()
        )?;
    }
    writeln!(output, "]")?;
    output.flush()
}

fn emit_rerun_if_changed(
    path: &Path,
    root: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> io::Result<()> {
    let link_metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let canonical = match path.canonicalize() {
        Ok(canonical) => canonical,
        Err(error)
            if link_metadata.file_type().is_symlink()
                || error.kind() == io::ErrorKind::NotFound =>
        {
            println!("cargo:rerun-if-changed={}", path.display());
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if !canonical.starts_with(root) {
        return Ok(());
    }

    println!("cargo:rerun-if-changed={}", path.display());

    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Ok(());
    }

    if !visited.insert(canonical) {
        return Ok(());
    }

    let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        emit_rerun_if_changed(&entry.path(), root, visited)?;
    }

    Ok(())
}
