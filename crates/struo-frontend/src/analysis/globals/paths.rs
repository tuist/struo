//! Path expansion over the active package and the workspace.

use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::Value;

use super::expansion::pattern_matches;
use super::ignore_files::IGNORE_FILE_TAG;
use super::observation::observed_paths_anchored;
use crate::analysis::store::analysis_active;
use crate::analysis::values::unpack_string_list;

#[starlark_module]
pub(super) fn path_globals(builder: &mut GlobalsBuilder) {
    fn private_path(path: &str) -> anyhow::Result<String> {
        Ok(struo_foundation::private_path(path)?)
    }

    #[allow(clippy::unnecessary_wraps)]
    fn private_empty_file() -> anyhow::Result<String> {
        Ok(struo_foundation::private_empty_file())
    }

    fn glob_components<'v>(
        pattern: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        glob::Pattern::new(pattern)?;
        let mut components = Vec::new();
        let mut start = 0;
        let mut chars = pattern.char_indices().peekable();
        while let Some((offset, character)) = chars.next() {
            if character == '[' {
                if chars.peek().is_some_and(|(_, character)| *character == '!') {
                    chars.next();
                }
                chars.next();
                for (_, character) in chars.by_ref() {
                    if character == ']' {
                        break;
                    }
                }
            } else if std::path::is_separator(character) {
                components.push(pattern[start..offset].to_owned());
                start = offset + character.len_utf8();
            }
        }
        components.push(pattern[start..].to_owned());
        Ok(eval.heap().alloc(components))
    }

    /// Match a path against a glob without consulting the filesystem.
    fn glob_matches(pattern: &str, path: &str) -> anyhow::Result<bool> {
        let pattern = glob::Pattern::new(pattern.strip_prefix("./").unwrap_or(pattern))?;
        Ok(pattern_matches(&pattern, path))
    }

    /// Expand a list of glob patterns against the active target's
    /// package directory. Returns sorted, deduplicated, workspace-
    /// relative file paths. `ignore_files` names ignore files, such as
    /// `.gitignore`, whose rules remove matches the way Git applies them;
    /// only files inside the workspace count. Schema parsing returns an
    /// empty list.
    fn glob<'v>(
        patterns: Value<'v>,
        exclude: Option<Value<'v>>,
        #[starlark(require = named)] symlinks: Option<&str>,
        #[starlark(require = named)] ignore_files: Option<Value<'v>>,
        #[starlark(require = named)] ignore_symlinks: Option<bool>,
        #[starlark(require = named)] workspace_relative: Option<bool>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let kind = match symlinks {
            None => "glob",
            Some("reject") => "glob_reject_symlinks",
            Some(value) => {
                anyhow::bail!("glob symlinks must be \"reject\" when specified, got `{value}`")
            }
        };
        anyhow::ensure!(
            symlinks.is_none() || !ignore_symlinks.unwrap_or(false),
            "glob cannot both reject and ignore symbolic links"
        );
        let heap = eval.heap();
        if !analysis_active() {
            return Ok(heap.alloc(Vec::<String>::new()));
        }
        let mut patterns = unpack_string_list(patterns, "patterns")?;
        let generated = take_generated_sources(&mut patterns);
        if patterns.is_empty() && !generated.is_empty() {
            return Ok(heap.alloc(generated));
        }
        let excludes = exclude
            .map(|value| unpack_string_list(value, "exclude"))
            .transpose()?
            .unwrap_or_default();
        let ignore_files = ignore_files
            .map(|value| unpack_string_list(value, "ignore_files"))
            .transpose()?
            .unwrap_or_default();
        anyhow::ensure!(
            symlinks.is_none() || ignore_files.is_empty(),
            "glob symlinks = \"reject\" cannot be combined with ignore_files"
        );
        let anchor = workspace_relative.unwrap_or(false).then_some("");
        if ignore_files.is_empty() {
            let kind = if ignore_symlinks.unwrap_or(false) {
                "glob_regular_files"
            } else {
                kind
            };
            let resolved = observed_paths_anchored(kind, anchor, &patterns, &excludes)?;
            return Ok(heap.alloc(with_generated(resolved.as_ref(), generated)));
        }
        if let Some(name) = ignore_files
            .iter()
            .find(|name| name.is_empty() || name.contains(['/', '\\']))
        {
            anyhow::bail!("ignore_files entries are file names, not paths: `{name}`");
        }
        // The ignore-file names travel with the patterns, so every record of
        // this expansion, including target outcome reuse, knows to look for
        // edits to them.
        let tagged = ignore_files
            .iter()
            .map(|name| format!("{IGNORE_FILE_TAG}{name}"))
            .chain(patterns)
            .collect::<Vec<_>>();
        let kind = if ignore_symlinks.unwrap_or(false) {
            "glob_regular_files_ignoring"
        } else {
            "glob_ignoring"
        };
        let resolved = observed_paths_anchored(kind, anchor, &tagged, &excludes)?;
        Ok(heap.alloc(with_generated(resolved.as_ref(), generated)))
    }

    /// Walk a package-relative directory and return sorted,
    /// deduplicated, workspace-relative file and symbolic-link paths.
    /// `excluded_paths` names root-relative paths whose trees should
    /// not be traversed. `excluded_names` prunes entries with an exact
    /// file name at any depth. Schema parsing returns an empty list.
    fn walk_files<'v>(
        root: &str,
        excluded_paths: Option<Value<'v>>,
        excluded_names: Option<Value<'v>>,
        include_empty_directories: Option<bool>,
        #[starlark(require = named)] workspace_relative: Option<bool>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let heap = eval.heap();
        if !analysis_active() {
            return Ok(heap.alloc(Vec::<String>::new()));
        }
        let excluded_paths = excluded_paths
            .map(|value| unpack_string_list(value, "excluded_paths"))
            .transpose()?
            .unwrap_or_default();
        let excluded_names = excluded_names
            .map(|value| unpack_string_list(value, "excluded_names"))
            .transpose()?
            .unwrap_or_default();
        // Memoised like `glob`: a target that walks the same tree for several
        // action input sets pays one walk, and the recorded answer is what a
        // later validation compares against. The two exclusion kinds are
        // tagged into one list so the memo key and the recorded answer keep
        // them apart.
        let excludes = excluded_paths
            .iter()
            .map(|path| format!("path:{path}"))
            .chain(excluded_names.iter().map(|name| format!("name:{name}")))
            .chain(
                include_empty_directories
                    .unwrap_or(false)
                    .then(|| "empty-dirs".to_string()),
            )
            .collect::<Vec<_>>();
        let anchor = workspace_relative.unwrap_or(false).then_some("");
        let resolved =
            observed_paths_anchored("walk_files", anchor, &[root.to_string()], &excludes)?;
        Ok(heap.alloc(resolved.as_ref().clone()))
    }

    /// Walk a package-relative directory and return one `path<NUL>target` string
    /// for every symbolic link under it, without following any. A target kind
    /// uses it to declare the files a linked input depends on with one walk
    /// and one recorded observation.
    fn walk_symlinks<'v>(
        root: &str,
        excluded_paths: Option<Value<'v>>,
        excluded_names: Option<Value<'v>>,
        #[starlark(require = named)] workspace_relative: Option<bool>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let heap = eval.heap();
        if !analysis_active() {
            return Ok(heap.alloc(Vec::<String>::new()));
        }
        let excluded_paths = excluded_paths
            .map(|value| unpack_string_list(value, "excluded_paths"))
            .transpose()?
            .unwrap_or_default();
        let excluded_names = excluded_names
            .map(|value| unpack_string_list(value, "excluded_names"))
            .transpose()?
            .unwrap_or_default();
        let excludes = excluded_paths
            .iter()
            .map(|path| format!("path:{path}"))
            .chain(excluded_names.iter().map(|name| format!("name:{name}")))
            .collect::<Vec<_>>();
        let anchor = workspace_relative.unwrap_or(false).then_some("");
        let resolved =
            observed_paths_anchored("walk_symlinks", anchor, &[root.to_string()], &excludes)?;
        Ok(heap.alloc(resolved.as_ref().clone()))
    }

    /// Walk a workspace-relative directory and return sorted, deduplicated,
    /// workspace-relative file and symbolic-link paths. Unlike `glob`, this
    /// does not follow symbolic links, so callers can inspect and explicitly
    /// materialize links whose destinations live outside the workspace.
    fn walk_workspace_files<'v>(
        root: &str,
        excluded_paths: Option<Value<'v>>,
        excluded_names: Option<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Value<'v>> {
        let heap = eval.heap();
        if !analysis_active() {
            return Ok(heap.alloc(Vec::<String>::new()));
        }
        let excluded_paths = excluded_paths
            .map(|value| unpack_string_list(value, "excluded_paths"))
            .transpose()?
            .unwrap_or_default();
        let excluded_names = excluded_names
            .map(|value| unpack_string_list(value, "excluded_names"))
            .transpose()?
            .unwrap_or_default();
        // Recorded and memoised like the other walks, and anchored at the
        // workspace root, which is what this one walks whichever target asks.
        let excludes = excluded_paths
            .iter()
            .map(|path| format!("path:{path}"))
            .chain(excluded_names.iter().map(|name| format!("name:{name}")))
            .collect::<Vec<_>>();
        let resolved = observed_paths_anchored(
            "walk_workspace_files",
            Some(""),
            &[root.to_string()],
            &excludes,
        )?;
        Ok(heap.alloc(resolved.as_ref().clone()))
    }
}

/// Remove from `patterns` the files `srcs` dependencies provide, which do not
/// exist until those dependencies build, and return them sorted.
fn take_generated_sources(patterns: &mut Vec<String>) -> Vec<String> {
    crate::analysis::store::with_store(|store| {
        let Some(store) = store else {
            return Vec::new();
        };
        if store.generated_sources.is_empty() {
            return Vec::new();
        }
        let mut generated = Vec::new();
        patterns.retain(|pattern| {
            if store.generated_sources.contains(pattern) {
                generated.push(pattern.clone());
                false
            } else {
                true
            }
        });
        generated.sort();
        generated.dedup();
        generated
    })
}

/// `matches` and `generated` as one sorted, deduplicated list.
fn with_generated(matches: &[String], generated: Vec<String>) -> Vec<String> {
    if generated.is_empty() {
        return matches.to_vec();
    }
    let mut paths = matches.to_vec();
    paths.extend(generated);
    paths.sort();
    paths.dedup();
    paths
}
