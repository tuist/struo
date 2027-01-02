//! `glob()` for `struo.star` files, with Bazel's `exclude_directories` and
//! `allow_empty`. Every expansion is recorded so loading notices paths that
//! start or stop matching.

use std::path::Path;

use anyhow::{bail, Context};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::list_or_tuple::UnpackListOrTuple;
use starlark::values::Value;
use walkdir::WalkDir;

use super::environment::{recorder, Glob};

pub(super) const MATCH: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: true,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

fn patterns(raw: &[String]) -> anyhow::Result<Vec<glob::Pattern>> {
    raw.iter()
        .map(|pattern| {
            glob::Pattern::new(pattern.strip_prefix("./").unwrap_or(pattern))
                .with_context(|| format!("invalid glob pattern `{pattern}`"))
        })
        .collect()
}

/// Workspace-relative directories below the package that match `include`
/// and no `exclude` pattern. Symbolic links are not followed.
fn directories(
    root: &Path,
    package: &str,
    include: &[String],
    exclude: &[String],
    hosted: Option<&[String]>,
) -> anyhow::Result<Vec<String>> {
    let (include, exclude) = (patterns(include)?, patterns(exclude)?);
    let selected = |relative: &str| {
        let found = |patterns: &[glob::Pattern]| {
            patterns
                .iter()
                .any(|pattern| pattern.matches_with(relative, MATCH))
        };
        found(&include) && !found(&exclude)
    };
    if let Some(paths) = hosted {
        let prefix = if package.is_empty() {
            String::new()
        } else {
            format!("{package}/")
        };
        return Ok(paths
            .iter()
            .filter(|p| p.strip_prefix(&prefix).is_some_and(selected))
            .cloned()
            .collect());
    }
    let directory = root.join(package);
    let mut matches = Vec::new();
    let walker = WalkDir::new(&directory)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().as_encoded_bytes();
            !name.starts_with(b".struo-scratch-")
                && (entry.depth() != 1 || !package.is_empty() || name != b".struo")
        });
    for entry in walker {
        let entry = entry.with_context(|| format!("walking `{}`", directory.display()))?;
        if !entry.file_type().is_dir() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(&directory)
            .ok()
            .and_then(Path::to_str)
            .with_context(|| format!("`{}` is not UTF-8", entry.path().display()))?;
        if selected(relative) {
            matches.push(if package.is_empty() {
                relative.to_owned()
            } else {
                format!("{package}/{relative}")
            });
        }
    }
    Ok(matches)
}

#[starlark_module]
pub(super) fn globals(builder: &mut GlobalsBuilder) {
    /// The paths in the package that match `include` and no `exclude`
    /// pattern, as patterns that each match one path.
    fn _struo_glob<'v>(
        include: UnpackListOrTuple<String>,
        exclude: UnpackListOrTuple<String>,
        exclude_directories: Value<'v>,
        allow_empty: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<Vec<String>> {
        let (include, exclude) = (include.items, exclude.items);
        if let Some(pattern) = include
            .iter()
            .chain(&exclude)
            .find(|pattern| pattern.starts_with('/') || pattern.split('/').any(|part| part == ".."))
        {
            bail!(
                "glob pattern `{pattern}` leaves the package; glob() matches files of this package only, as in Bazel. Declare a `filegroup` in the other package and name it in `srcs`, such as `srcs = [\"../shared/files\"]`"
            );
        }
        let with_directories = match (
            exclude_directories.unpack_bool(),
            exclude_directories.unpack_i32(),
        ) {
            (Some(exclude), _) => !exclude,
            (_, Some(0)) => true,
            (_, Some(1)) => false,
            _ => bail!("glob(exclude_directories = ...) takes 0 or 1, got `{exclude_directories}`"),
        };
        let allow_empty = if allow_empty.is_none() {
            true
        } else {
            allow_empty.unpack_bool().with_context(|| {
                format!("glob(allow_empty = ...) takes True or False, got `{allow_empty}`")
            })?
        };
        let recorder = recorder(eval)?;
        let mut record = recorder.0.borrow_mut();
        let (root, package) = (record.root.clone(), record.package.clone());
        let files_only = |exclude: &[String]| -> anyhow::Result<Vec<String>> {
            let mut matches =
                crate::analysis::expand_globs_with_excludes(&root, &package, &include, exclude)?;
            matches.sort();
            matches.dedup();
            Ok(matches)
        };
        let with_directories_of = |mut matches: Vec<String>, exclude: &[String]| {
            if with_directories {
                matches.extend(directories(
                    &root,
                    &package,
                    &include,
                    exclude,
                    record.hosted_directories.as_deref(),
                )?);
                matches.sort();
                matches.dedup();
            }
            anyhow::Ok(matches)
        };
        let files = files_only(&exclude)?;
        let matches = with_directories_of(files.clone(), &exclude)?;
        let prefix = if package.is_empty() {
            String::new()
        } else {
            format!("{package}/")
        };
        let relative = |path: &str| {
            path.strip_prefix(prefix.as_str())
                .unwrap_or(path)
                .to_owned()
        };
        if !allow_empty {
            let unfiltered = with_directories_of(files_only(&[])?, &[])?;
            for (raw, pattern) in include.iter().zip(patterns(&include)?) {
                if !unfiltered
                    .iter()
                    .any(|path| pattern.matches_with(&relative(path), MATCH))
                {
                    bail!("glob pattern \"{raw}\" matches nothing in package `{package}`, and glob(allow_empty = False) requires every pattern to match");
                }
            }
            if matches.is_empty() {
                bail!("glob(allow_empty = False) matched only paths that `exclude` removes");
            }
        }
        if with_directories {
            let contents = include
                .iter()
                .map(|pattern| format!("{}/**", pattern.trim_end_matches('/')))
                .collect::<Vec<_>>();
            let mut inside =
                crate::analysis::expand_globs_with_excludes(&root, &package, &contents, &[])?;
            inside.sort();
            inside.dedup();
            record.globs.push(Glob {
                package: package.clone(),
                include: contents,
                exclude: Vec::new(),
                matches: inside,
            });
        }
        record.globs.push(Glob {
            package: package.clone(),
            include,
            exclude,
            matches: files,
        });
        Ok(matches
            .iter()
            .map(|path| glob::Pattern::escape(&relative(path)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::starlark_manifest::read_manifests;
    use crate::starlark_manifest::tests::{error, manifest, write};
    use crate::LoadingInputs;

    fn srcs(root: &std::path::Path, package: &str) -> Vec<String> {
        manifest(root, package)["target"][0]["srcs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| path.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn exclude_directories_zero_adds_matching_directories() {
        let temp = tempfile::tempdir().unwrap();
        for file in ["data/a.txt", "data/sub/b.txt", "data/skip/c.txt"] {
            write(temp.path(), &format!("pkg/{file}"), "");
        }
        write(
            temp.path(),
            "pkg/struo.star",
            "c_library(name = \"t\", srcs = glob([\"data/*\"], exclude = [\"data/skip\"], exclude_directories = 0))\n",
        );
        assert_eq!(srcs(temp.path(), "pkg"), ["data/a.txt", "data/sub"]);
        write(
            temp.path(),
            "pkg/struo.star",
            "c_library(name = \"t\", srcs = glob([\"data/*\"]))\n",
        );
        assert_eq!(srcs(temp.path(), "pkg"), ["data/a.txt"]);
    }

    #[test]
    fn patterns_that_leave_the_package_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "shared/a.c", "");
        for pattern in ["../shared/*.c", "/shared/*.c", "src/../../shared/*.c"] {
            write(
                temp.path(),
                "pkg/struo.star",
                &format!("c_library(name = \"t\", srcs = glob([\"{pattern}\"]))\n"),
            );
            let message = error(temp.path());
            assert!(
                message.contains("leaves the package"),
                "{pattern}: {message}"
            );
            assert!(message.contains("filegroup"), "{message}");
        }
    }

    #[test]
    fn a_new_matching_directory_invalidates_loading() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "struo.star", "");
        write(temp.path(), "pkg/data/sub/b.txt", "");
        write(
            temp.path(),
            "pkg/struo.star",
            "c_library(name = \"t\", srcs = glob([\"data/*\"], exclude_directories = 0))\n",
        );
        let mut loading = LoadingInputs::default();
        read_manifests(temp.path(), &mut loading).unwrap();
        loading.validate_current().unwrap();
        write(temp.path(), "pkg/data/new/c.txt", "");
        assert!(loading.validate_current().is_err());
    }

    #[test]
    fn allow_empty_false_requires_every_pattern_and_the_result_to_match() {
        let temp = tempfile::tempdir().unwrap();
        write(temp.path(), "pkg/a.c", "");
        let cases = [
            (
                "glob([\"*.c\", \"*.h\"], allow_empty = False)",
                Some("\"*.h\" matches nothing"),
            ),
            (
                "glob([\"*.c\"], exclude = [\"a.c\"], allow_empty = False)",
                Some("`exclude` removes"),
            ),
            ("glob([\"*.h\"])", None),
            ("glob([\"*.c\"], allow_empty = False)", None),
        ];
        for (call, expected) in cases {
            write(
                temp.path(),
                "pkg/struo.star",
                &format!("c_library(name = \"t\", srcs = {call})\n"),
            );
            match expected {
                Some(expected) => {
                    let message = error(temp.path());
                    assert!(message.contains(expected), "{call}: {message}");
                }
                None => {
                    manifest(temp.path(), "pkg");
                }
            }
        }
    }
}
