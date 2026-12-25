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

    // Relative to the package, where build scripts run: released Struo versions
    // misread absolute paths on Windows and would reuse another prelude.
    let prelude = PathBuf::from("prelude");
    let root = prelude.canonicalize()?;
    let mut visited = BTreeSet::new();
    emit_rerun_if_changed(&prelude, &root, &mut visited)?;
    let level = 19;
    write_export_index(&root, level)?;
    write_example_bundle(&root, level)
}

type StringLists<'a> = Vec<(&'a str, Vec<&'a str>)>;

fn write_prelude_index(entries: &[(String, Vec<u8>)]) -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let empty = || fs::write(out.join("prelude_index.rs"), "None\n");
    let file = |path: &str| {
        entries
            .iter()
            .find(|(name, _)| name == path)
            .and_then(|(_, bytes)| std::str::from_utf8(bytes).ok())
    };
    let Some(index) = file("index.star") else {
        return empty();
    };
    let digest = blake3::hash(index.as_bytes());
    let Ok(ast) = AstModule::parse("index.star", index.to_owned(), &Dialect::Standard) else {
        return empty();
    };
    // Computed indexes keep using the runtime evaluator.
    let Stmt::Statements(statements) = &ast.statement().node else {
        return empty();
    };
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
    let mut composed_hasher = blake3::Hasher::new();
    let mut composed_len: usize = 0;
    for source in &sources {
        let Some(bytes) = file(source) else {
            return empty();
        };
        composed_hasher.update(bytes.as_bytes());
        composed_hasher.update(b"\n");
        composed_len = composed_len.saturating_add(bytes.len() + 1);
    }
    let composed_digest = composed_hasher.finalize();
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
            "Some(({:?}, &{sources:?}, &[{}], &[{}], {:?}, {composed_len}usize))\n",
            digest.as_bytes(),
            pairs(dependencies),
            pairs(kinds),
            composed_digest.as_bytes()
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

fn write_export_index(root: &Path, compression_level: i32) -> io::Result<()> {
    let mut paths = fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()?;
    paths.sort_by_key(fs::DirEntry::file_name);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let mut output = BufWriter::new(fs::File::create(out_dir.join("prelude_exports.rs"))?);
    let mut files = Vec::new();
    let mut bundle_entries: Vec<(String, Vec<u8>)> = Vec::new();
    for entry in paths {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        let bytes = fs::read(entry.path())?;
        if Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("star"))
        {
            if let Ok(source) = String::from_utf8(bytes.clone()) {
                if let Ok(found) = export_definitions::definitions(name, &source) {
                    files.push((name.to_owned(), source, found));
                }
            }
        }
        bundle_entries.push((name.to_owned(), bytes));
    }
    write_prelude_index(&bundle_entries)?;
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
        bundle_entries.push((format!("declarations/{name}"), declarations.into_bytes()));
        writeln!(
            output,
            "    ({name:?}, {:?}, &{:?}, &{:?}),",
            digest.as_bytes(),
            found.exports.iter().collect::<Vec<_>>(),
            found.functions.iter().collect::<Vec<_>>()
        )?;
    }
    writeln!(output, "]")?;
    output.flush()?;
    write_indexed_compressed_entries(
        &out_dir.join("prelude_sources.bin.zst"),
        &out_dir.join("prelude_source_entries.rs"),
        &mut bundle_entries,
        compression_level,
    )
}

fn write_indexed_compressed_entries(
    data_destination: &Path,
    index_destination: &Path,
    entries: &mut [(String, Vec<u8>)],
    compression_level: i32,
) -> io::Result<()> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut data = Vec::new();
    let mut index = BufWriter::new(fs::File::create(index_destination)?);
    writeln!(index, "&[")?;
    for (key, value) in entries.iter() {
        let compressed = zstd::stream::encode_all(value.as_slice(), compression_level)?;
        let start = data.len();
        let len = compressed.len();
        data.extend_from_slice(&compressed);
        writeln!(index, "    ({key:?}, {start}usize, {len}usize),")?;
    }
    writeln!(index, "]")?;
    index.flush()?;
    fs::write(data_destination, data)
}

fn write_example_bundle(root: &Path, compression_level: i32) -> io::Result<()> {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
    let mut dirs = BTreeSet::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    collect_example_tree(root, root, &mut dirs, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut dir_out = BufWriter::new(fs::File::create(out_dir.join("prelude_example_dirs.rs"))?);
    writeln!(dir_out, "&[")?;
    for dir in &dirs {
        writeln!(dir_out, "    {dir:?},")?;
    }
    writeln!(dir_out, "]")?;
    dir_out.flush()?;

    write_compressed_bundle(
        &out_dir.join("prelude_examples.bin.zst"),
        &files,
        compression_level,
    )
}

fn collect_example_tree(
    dir: &Path,
    root: &Path,
    dirs: &mut BTreeSet<String>,
    files: &mut Vec<(String, Vec<u8>)>,
) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        let relative = path.strip_prefix(root).expect("path is under prelude root");
        if relative
            .components()
            .any(|component| component.as_os_str() == ".struo")
        {
            continue;
        }
        let key = relative
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        if file_type.is_dir() {
            dirs.insert(key);
            collect_example_tree(&path, root, dirs, files)?;
        } else if file_type.is_file() && dir != root {
            files.push((key, fs::read(&path)?));
        }
    }
    Ok(())
}

fn write_compressed_bundle(
    destination: &Path,
    entries: &[(String, Vec<u8>)],
    compression_level: i32,
) -> io::Result<()> {
    let total_bytes: usize = 4 + entries
        .iter()
        .map(|(k, v)| 8 + k.len() + v.len())
        .sum::<usize>();
    let mut raw = Vec::with_capacity(total_bytes);
    raw.extend_from_slice(
        &(u32::try_from(entries.len()).expect("entry count fits u32")).to_le_bytes(),
    );
    for (key, value) in entries {
        raw.extend_from_slice(&(u32::try_from(key.len()).expect("key len fits u32")).to_le_bytes());
        raw.extend_from_slice(key.as_bytes());
        raw.extend_from_slice(
            &(u32::try_from(value.len()).expect("value len fits u32")).to_le_bytes(),
        );
        raw.extend_from_slice(value);
    }
    let compressed = zstd::stream::encode_all(raw.as_slice(), compression_level)?;
    fs::write(destination, compressed)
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
