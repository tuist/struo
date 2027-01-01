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
            let mut cards = false;
            for line in source.lines() {
                if line.starts_with("::: cards") {
                    cards = true;
                } else if line == ":::" {
                    cards = false;
                } else if cards {
                    if let Some((_, link)) = line.strip_prefix("- ").and_then(|s| s.split_once(' '))
                    {
                        writeln!(markdown, "- {link}\n\n  Example prompt (ask before installing tools or dependencies):").unwrap();
                    } else if let Some(prompt) = line.strip_prefix("  ") {
                        writeln!(markdown, "  > {prompt}").unwrap();
                    } else if line.is_empty() {
                        markdown.push('\n');
                    }
                } else if !line.starts_with("::: ") && line != "<!-- reference -->" {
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
