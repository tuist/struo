use std::{collections::BTreeMap, env, fmt::Write, fs, io, path::Path};

fn main() -> io::Result<()> {
    let root = Path::new("../../web/priv/docs");
    let mut pages = BTreeMap::new();
    for tree in ["guide", "examples", "reference"] {
        let dir = root.join(tree);
        println!("cargo:rerun-if-changed={}", dir.display());
        for entry in walkdir::WalkDir::new(dir) {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type().is_file() || path.extension().is_none_or(|ext| ext != "md") {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap();
            if relative.starts_with("reference/cli")
                || relative == Path::new("reference/mcp/tools.md")
            {
                continue;
            }
            let id = relative
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");
            let id = id.strip_suffix("/index").unwrap_or(&id);
            let source = fs::read_to_string(path)?;
            let mut markdown = String::new();
            for line in source.lines() {
                if let Some(link) = line.strip_prefix("::: prompt ") {
                    writeln!(
                        markdown,
                        "{link}\n\nExample prompt (ask before installing tools or dependencies):\n"
                    )
                    .unwrap();
                } else if line != ":::" && !line.starts_with("::: ") {
                    markdown.push_str(line);
                    markdown.push('\n');
                }
            }
            assert!(
                pages.insert(id.to_owned(), markdown).is_none(),
                "duplicate docs page: {id}"
            );
        }
    }
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("docs.json.zst");
    let mut encoder = zstd::Encoder::new(fs::File::create(out)?, 9)?;
    serde_json::to_writer(&mut encoder, &pages)?;
    encoder.finish()?;
    Ok(())
}
