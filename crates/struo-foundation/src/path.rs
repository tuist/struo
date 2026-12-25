//! Workspace-relative paths.
//!
//! Action working directories must be expressed as paths relative to the
//! workspace root, not absolute filesystem paths. This is what lets two
//! developers (or CI and a developer) share cache entries: their
//! workspaces live at different absolute paths but the relative
//! structure is the same.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WorkspacePathError {
    #[error("workspace path must be relative, got `{0}`")]
    Absolute(String),
    #[error("workspace path must not escape the workspace, got `{0}`")]
    Escape(String),
    #[error("workspace path component is not valid utf-8: `{0}`")]
    NonUtf8(String),
}

/// A normalized, workspace-relative logical path.
///
/// Stored as a forward-slash-joined `String` regardless of host OS so
/// that the on-the-wire form (and therefore the action digest) is
/// portable across Linux, macOS, and Windows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorkspacePath(String);

impl WorkspacePath {
    /// The empty path - equivalent to "the workspace root".
    pub fn root() -> Self {
        Self(String::new())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Resolve against an absolute workspace root.
    pub fn resolve(&self, workspace: &Path) -> PathBuf {
        if self.0.is_empty() {
            workspace.to_path_buf()
        } else {
            workspace.join(&self.0)
        }
    }

    /// The path below `prefix`, or `None` when this path is not inside it.
    /// An empty prefix is the workspace root and contains every path.
    pub fn strip_prefix(&self, prefix: &WorkspacePath) -> Option<&str> {
        if prefix.0.is_empty() {
            return Some(&self.0);
        }
        self.0
            .strip_prefix(prefix.0.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
    }

    /// This path with `relative` appended as further components.
    pub fn join(&self, relative: &str) -> std::result::Result<Self, WorkspacePathError> {
        Self::from_package_relative(&self.0, relative)
    }

    /// Build a workspace path from a package directory and a
    /// package-relative source path. Mirrors the ad-hoc string joins
    /// every plugin used to do by hand and routes the result through
    /// the same validation as [`WorkspacePath::try_from`], so a `..`
    /// in the declared source still surfaces as a structured error.
    pub fn from_package_relative(
        package: &str,
        src: &str,
    ) -> std::result::Result<Self, WorkspacePathError> {
        let src = Self::try_from(src)?;
        let joined = if package.is_empty() {
            src.0
        } else {
            format!("{package}/{src}")
        };
        Self::try_from(joined)
    }
}

impl TryFrom<String> for WorkspacePath {
    type Error = WorkspacePathError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let path = Path::new(&raw);
        if path.is_absolute() {
            return Err(WorkspacePathError::Absolute(raw));
        }
        let mut offset = 0;
        let mut normalized = true;
        for comp in path.components() {
            match comp {
                Component::Normal(s) => match s.to_str() {
                    Some(s) => {
                        if offset > 0 {
                            normalized &= raw.as_bytes().get(offset) == Some(&b'/');
                            offset += 1;
                        }
                        normalized &= raw.get(offset..offset + s.len()) == Some(s);
                        offset += s.len();
                    }
                    None => return Err(WorkspacePathError::NonUtf8(raw)),
                },
                Component::CurDir => {}
                Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                    return Err(WorkspacePathError::Escape(raw));
                }
            }
        }
        if normalized && offset == raw.len() {
            return Ok(Self(raw));
        }
        let mut normalized = String::with_capacity(raw.len());
        for component in path.components() {
            if let Component::Normal(component) = component {
                if !normalized.is_empty() {
                    normalized.push('/');
                }
                normalized.push_str(component.to_str().expect("validated component"));
            }
        }
        Ok(Self(normalized))
    }
}

impl TryFrom<&str> for WorkspacePath {
    type Error = WorkspacePathError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from(value.to_string())
    }
}

impl FromStr for WorkspacePath {
    type Err = WorkspacePathError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::try_from(raw)
    }
}

impl From<WorkspacePath> for String {
    fn from(p: WorkspacePath) -> String {
        p.0
    }
}

impl fmt::Display for WorkspacePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for WorkspacePath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<Path> for WorkspacePath {
    fn as_ref(&self) -> &Path {
        Path::new(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_relative_path() {
        let p = WorkspacePath::try_from("crates/struo-cli").unwrap();
        assert_eq!(p.as_str(), "crates/struo-cli");
    }

    #[test]
    fn normalizes_dot_components() {
        for (raw, expected) in [
            ("./crates/./struo-cli", "crates/struo-cli"),
            ("crates//struo-cli/", "crates/struo-cli"),
            ("./é/./文件//", "é/文件"),
            ("é/文件", "é/文件"),
            ("././", ""),
        ] {
            assert_eq!(WorkspacePath::try_from(raw).unwrap().as_str(), expected);
            assert_eq!(
                WorkspacePath::try_from(raw.to_owned()).unwrap().as_str(),
                expected
            );
        }
    }

    #[test]
    fn rejects_absolute_paths() {
        assert!(matches!(
            WorkspacePath::try_from("/tmp/foo"),
            Err(WorkspacePathError::Absolute(_))
        ));
    }

    #[test]
    fn rejects_parent_escapes() {
        assert!(matches!(
            WorkspacePath::try_from("../sibling"),
            Err(WorkspacePathError::Escape(_))
        ));
        assert!(matches!(
            WorkspacePath::try_from("crates/../../escape"),
            Err(WorkspacePathError::Escape(_))
        ));
    }

    #[test]
    fn empty_is_root() {
        let p = WorkspacePath::try_from("").unwrap();
        assert!(p.as_str().is_empty());
        assert_eq!(p.resolve(Path::new("/ws")), Path::new("/ws"));
    }

    #[test]
    fn resolves_against_workspace() {
        let p = WorkspacePath::try_from("crates/struo-cli").unwrap();
        assert_eq!(
            p.resolve(Path::new("/ws")),
            Path::new("/ws/crates/struo-cli")
        );
    }

    #[test]
    fn from_package_relative_joins_and_validates() {
        let inside = WorkspacePath::from_package_relative("crates/foo", "src/main.rs").unwrap();
        assert_eq!(inside.as_str(), "crates/foo/src/main.rs");
        let root = WorkspacePath::from_package_relative("", "main.rs").unwrap();
        assert_eq!(root.as_str(), "main.rs");
    }

    #[test]
    fn from_package_relative_rejects_absolute_sources() {
        assert!(matches!(
            WorkspacePath::from_package_relative("pkg", "/tmp/source.rs"),
            Err(WorkspacePathError::Absolute(_))
        ));
    }

    #[test]
    fn from_package_relative_rejects_escapes() {
        // The frontend collects whatever the user wrote in a `srcs`
        // entry; preventing the join from escaping the package is a
        // workspace-path concern, not a per-plugin one.
        let err = WorkspacePath::from_package_relative("pkg", "../escape.rs").unwrap_err();
        assert!(matches!(err, WorkspacePathError::Escape(_)));
    }
}
