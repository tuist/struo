use std::path::{Component, Path};

/// Paths are workspace-relative, or start with `./` or `../` to resolve
/// from the loading file's directory.
pub(super) fn resolve(from: &str, literal: &str) -> Result<String, String> {
    let invalid = |reason: &str| format!("load(\"{literal}\") {reason}");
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
