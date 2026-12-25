//! Whether a command's result belongs to the checkout that ran it.
//!
//! The environment values a depfile reports are how a command learns where
//! the checkout is, and they come in two kinds. A value that names a source
//! location may have been used to read files no depfile lists, so its result
//! always stays with the checkout. A value that only names the build output
//! tree names files other actions produced, which the action's key already
//! holds by content. All such a value can leave behind is its own text, so
//! the result stays with the checkout only when an output holds that text.

use std::path::Path;

use aho_corasick::AhoCorasick;
use anyhow::{Context, Result};

use super::super::lowering::canonical_action_value;

/// Where the build output tree sits below a workspace.
const OUTPUT_TREE: [&str; 2] = [".struo", "out"];

/// How the environment values a command read name the workspace.
#[derive(Debug, PartialEq)]
enum Naming {
    Nowhere,
    /// Only below the build output tree.
    Outputs,
    /// At a location that holds sources.
    Sources,
}

/// Whether a result whose command read `environment` and wrote `outputs`
/// names this checkout.
pub(super) fn named<'a>(
    workspace: &Path,
    environment: &[String],
    outputs: impl Iterator<Item = &'a str>,
) -> Result<bool> {
    match naming(workspace, environment) {
        Naming::Nowhere => Ok(false),
        Naming::Sources => Ok(true),
        Naming::Outputs => held(workspace, outputs),
    }
}

fn naming(root: &Path, environment: &[String]) -> Naming {
    let workspace = root.to_string_lossy();
    let workspace = workspace.trim_end_matches(['/', '\\']);
    let mut naming = Naming::Nowhere;
    if workspace.is_empty() {
        return naming;
    }
    for value in environment {
        let mut names_workspace = false;
        let mut rest = value.as_str();
        while let Some(index) = rest.find(workspace) {
            rest = &rest[index + workspace.len()..];
            if !ends_path(rest) {
                continue;
            }
            if !below_output_tree(rest) {
                return Naming::Sources;
            }
            names_workspace = true;
        }
        if names_workspace {
            naming = Naming::Outputs;
        } else if canonical_action_value(value, root) != *value {
            // A host location outside the workspace that differs between
            // machines, such as a data directory.
            return Naming::Sources;
        }
    }
    naming
}

/// Whether `rest`, the text after a workspace path, starts where that path
/// ends: the same boundaries `canonical_action_value` accepts.
fn ends_path(rest: &str) -> bool {
    rest.chars().next().is_none_or(|next| {
        next.is_whitespace() || matches!(next, '/' | '\\' | '"' | '\'' | ':' | ';' | '=' | ',')
    })
}

fn below_output_tree(rest: &str) -> bool {
    let mut rest = rest;
    for component in OUTPUT_TREE {
        let Some(after) = rest
            .strip_prefix(['/', '\\'])
            .and_then(|rest| rest.strip_prefix(component))
        else {
            return false;
        };
        rest = after;
    }
    rest.is_empty() || rest.starts_with(['/', '\\'])
}

/// Whether any output file, or the target of any output link, holds the
/// workspace path as commands see it or as the filesystem resolves it.
pub(crate) fn held<'a>(workspace: &Path, outputs: impl Iterator<Item = &'a str>) -> Result<bool> {
    let mut spellings = vec![struo_core::command_path(workspace)];
    if let Ok(canonical) = std::fs::canonicalize(workspace) {
        spellings.push(struo_core::command_path(&canonical));
    }
    spellings.dedup();
    let spellings = AhoCorasick::new(&spellings).context("matching the workspace path")?;
    for output in outputs {
        let root = super::workspace_path(output)?.resolve(workspace);
        for entry in walkdir::WalkDir::new(&root).follow_links(false) {
            let entry = match entry {
                Ok(entry) => entry,
                // An output the command did not write holds nothing.
                Err(error) if error.io_error().is_some_and(is_absent) => continue,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("reading output `{}`", root.display()))
                }
            };
            let path = entry.path();
            let holds = if entry.file_type().is_symlink() {
                let target = std::fs::read_link(path)
                    .with_context(|| format!("reading link `{}`", path.display()))?;
                spellings.is_match(target.to_string_lossy().as_bytes())
            } else if entry.file_type().is_file() {
                let file = std::fs::File::open(path)
                    .with_context(|| format!("reading output `{}`", path.display()))?;
                spellings
                    .stream_find_iter(file)
                    .next()
                    .transpose()
                    .with_context(|| format!("reading output `{}`", path.display()))?
                    .is_some()
            } else {
                false
            };
            if holds {
                tracing::debug!(output = %path.display(), "output holds the checkout path");
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn is_absent(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naming_of(values: &[&str]) -> Naming {
        let values = values
            .iter()
            .map(|value| (*value).to_string())
            .collect::<Vec<_>>();
        naming(Path::new("/w/app"), &values)
    }

    #[test]
    fn values_name_sources_outputs_or_nothing() {
        assert_eq!(naming_of(&["1.2.3", "/w/apps/tool", "/w"]), Naming::Nowhere);
        assert_eq!(
            naming_of(&["/w/app/.struo/out/pkg/build", "/w/app/.struo/out"]),
            Naming::Outputs
        );
        assert_eq!(naming_of(&["/w/app/crates/pkg"]), Naming::Sources);
        assert_eq!(naming_of(&["/w/app"]), Naming::Sources);
        // Neither a sibling of the output tree nor a name that only starts
        // like it is below it.
        assert_eq!(naming_of(&["/w/app/.struo/outside"]), Naming::Sources);
        assert_eq!(naming_of(&["/w/app/.struo/locks"]), Naming::Sources);
        // One source location among output locations decides.
        assert_eq!(
            naming_of(&["/w/app/.struo/out/a:/w/app/src:/w/app/.struo/out/b"]),
            Naming::Sources
        );
    }

    #[test]
    fn an_output_location_counts_only_when_an_output_holds_the_path() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let path = struo_core::command_path(root);
        std::fs::create_dir_all(root.join(".struo/out/pkg/tree/nested")).unwrap();
        std::fs::write(root.join(".struo/out/pkg/lib"), b"\0compiled\0").unwrap();
        std::fs::write(root.join(".struo/out/pkg/tree/nested/a"), b"plain").unwrap();
        let environment = [format!("{path}/.struo/out/pkg/build")];
        let outputs = [
            ".struo/out/pkg/lib",
            ".struo/out/pkg/tree",
            ".struo/out/pkg/absent",
        ];
        let named = || named(root, &environment, outputs.into_iter()).unwrap();
        assert!(!named());

        // Further into a file than one read reaches, and inside a directory.
        let mut bytes = vec![b'x'; 3 * 1024 * 1024];
        bytes.extend_from_slice(format!("{path}/.struo/out/pkg/build/generated").as_bytes());
        std::fs::write(root.join(".struo/out/pkg/tree/nested/a"), &bytes).unwrap();
        assert!(named());
        std::fs::write(root.join(".struo/out/pkg/tree/nested/a"), b"plain").unwrap();
        assert!(!named());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("src"), root.join(".struo/out/pkg/tree/link"))
                .unwrap();
            assert!(named());
        }
    }

    #[test]
    fn a_source_location_counts_whatever_the_outputs_hold() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let environment = [format!("{}/crates/pkg", struo_core::command_path(root))];
        assert!(named(root, &environment, std::iter::empty()).unwrap());
        assert!(!named(root, &["1.2.3".to_string()], std::iter::empty()).unwrap());
    }
}
