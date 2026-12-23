use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use crate::error::{Error, Result};

use super::{
    display_relative, marker_is_pattern, segment_capture, NativeProjectMatch, NativeProjectSchema,
};

mod memory;

use memory::{RetainedMatches, MAX_RETAINED_MATCH_BYTES};

pub(super) fn detect_native_projects_with_schemas(
    root: &Path,
    schemas: &[NativeProjectSchema],
    boundary: &crate::workspace::WorkspaceScan,
) -> Result<(Vec<NativeProjectMatch>, usize)> {
    detect_native_projects_with_limit(root, schemas, boundary, MAX_RETAINED_MATCH_BYTES)
}

fn detect_native_projects_with_limit(
    root: &Path,
    schemas: &[NativeProjectSchema],
    boundary: &crate::workspace::WorkspaceScan,
    retained_match_limit: usize,
) -> Result<(Vec<NativeProjectMatch>, usize)> {
    if schemas.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let (mut matches, mut visited_entries) =
        scan_projects(root, schemas, boundary, retained_match_limit)?;
    for schema in schemas.iter().filter(|schema| !schema.members.is_empty()) {
        let members = matches
            .iter()
            .filter(|matched| matched.native_project == schema.name)
            .flat_map(|matched| {
                let parent = glob::Pattern::escape(&matched.package);
                schema.members.iter().map(move |member| {
                    if parent.is_empty() {
                        member.clone()
                    } else {
                        format!("{parent}/{member}")
                    }
                })
            })
            .collect::<Vec<_>>();
        let (found, visited) = scan_projects(
            root,
            std::slice::from_ref(schema),
            &boundary.with_projects(&members)?,
            retained_match_limit,
        )?;
        visited_entries += visited;
        for matched in found {
            if !matches.contains(&matched) {
                matches.push(matched);
            }
        }
    }
    // An owning native project (an Xcode workspace, a Bazel root, and so on)
    // hides every nested match beneath it, regardless of ecosystem, but never
    // suppresses matches that live at the exact same package: a Bazel
    // MODULE.bazel and a Cargo.toml side by side at the same directory each
    // surface as their own seed so a user can select the one they mean. This
    // is what makes the mixed-ecosystem case (a subproject that is both a
    // Bazel and a Cargo workspace at its root) load both seeds.
    let owning_packages = matches
        .iter()
        .filter_map(|matched| {
            let schema = schemas
                .iter()
                .find(|schema| schema.name == matched.native_project)?;
            (schema.owns_descendants || !schema.owned_descendant_dirs.is_empty())
                .then(|| (matched.package.clone(), schema))
        })
        .collect::<Vec<_>>();
    matches.retain(|matched| {
        !owning_packages.iter().any(|(owner_pkg, schema)| {
            if owner_pkg == &matched.package {
                return false;
            }
            let relative = if owner_pkg.is_empty() {
                Path::new(&matched.package)
            } else if let Ok(relative) = Path::new(&matched.package).strip_prefix(owner_pkg) {
                relative
            } else {
                return false;
            };
            schema.owns_descendants
                || schema
                    .owned_descendant_dirs
                    .iter()
                    .any(|dir| relative.starts_with(dir))
        })
    });
    matches.sort_unstable_by(|left, right| {
        left.package
            .cmp(&right.package)
            .then(left.native_project.cmp(&right.native_project))
    });
    Ok((matches, visited_entries))
}

/// The projects in the directories `boundary` names.
fn scan_projects(
    root: &Path,
    schemas: &[NativeProjectSchema],
    boundary: &crate::workspace::WorkspaceScan,
    retained_match_limit: usize,
) -> Result<(Vec<NativeProjectMatch>, usize)> {
    let directories = boundary.project_directories(root, &|name| {
        schemas
            .iter()
            .all(|schema| schema.exclude.iter().any(|excluded| excluded == name))
    })?;
    let mut scan = DiscoveryScan::new(root, schemas, boundary, retained_match_limit)?;
    let mut visited_entries = 0;
    for directory in &directories {
        for entry in WalkDir::new(root.join(directory))
            .max_depth(1)
            .follow_links(false)
        {
            let entry = entry.map_err(|source| Error::Walk {
                root: root.display().to_string(),
                source,
            })?;
            let hidden = entry
                .file_name()
                .to_str()
                .is_none_or(|name| name.starts_with('.'));
            if entry.depth() == 0 || (entry.file_type().is_file() && !hidden) {
                visited_entries += 1;
                scan.visit(&entry)?;
            }
        }
    }
    Ok((scan.finish(), visited_entries))
}

struct DiscoveryScan<'a> {
    root: &'a Path,
    schemas: &'a [NativeProjectSchema],
    boundary: &'a crate::workspace::WorkspaceScan,
    stop_markers: BTreeMap<&'a str, Vec<usize>>,
    descend_markers: BTreeMap<&'a str, Vec<usize>>,
    descend_patterns: Vec<(&'a str, Vec<usize>)>,
    stop_schema_count: usize,
    has_non_stop_schema: bool,
    retained: RetainedMatches,
    listing: DirectoryNames,
}

impl<'a> DiscoveryScan<'a> {
    fn new(
        root: &'a Path,
        schemas: &'a [NativeProjectSchema],
        boundary: &'a crate::workspace::WorkspaceScan,
        retained_match_limit: usize,
    ) -> Result<Self> {
        let mut stop_markers = BTreeMap::<&str, Vec<usize>>::new();
        let mut descend_markers = BTreeMap::<&str, Vec<usize>>::new();
        let mut descend_pattern_indices = BTreeMap::<&str, Vec<usize>>::new();
        for (index, schema) in schemas.iter().enumerate() {
            let primary = schema.markers[0].as_str();
            let markers = if schema.on_match != "descend" {
                &mut stop_markers
            } else if marker_is_pattern(primary) {
                &mut descend_pattern_indices
            } else {
                &mut descend_markers
            };
            markers.entry(primary).or_default().push(index);
        }
        let stop_schema_count = schemas
            .iter()
            .filter(|schema| schema.on_match == "stop")
            .count();
        let has_non_stop_schema = schemas.iter().any(|schema| schema.on_match != "stop");
        Ok(Self {
            root,
            schemas,
            boundary,
            stop_markers,
            descend_markers,
            descend_patterns: descend_pattern_indices.into_iter().collect(),
            stop_schema_count,
            has_non_stop_schema,
            retained: RetainedMatches::new(root, schemas.len(), retained_match_limit)?,
            listing: DirectoryNames::default(),
        })
    }

    fn depth(&self, path: &Path) -> usize {
        path.strip_prefix(self.root)
            .map_or(0, |relative| relative.components().count())
    }

    fn visit(&mut self, entry: &walkdir::DirEntry) -> Result<()> {
        if entry.file_type().is_file() {
            let Some(name) = entry.file_name().to_str() else {
                return Ok(());
            };
            let patterns = self
                .descend_patterns
                .iter()
                .filter(|(pattern, _)| segment_capture(pattern, name).is_some())
                .map(|(_, indices)| indices);
            let mut matching = self
                .descend_markers
                .get(name)
                .into_iter()
                .chain(patterns)
                .peekable();
            if matching.peek().is_none() {
                return Ok(());
            }
            let package = entry.path().parent().unwrap_or(self.root);
            let package_name = display_relative(self.root, package);
            let primary_markers = [name.to_string()];
            let depth = self.depth(entry.path());
            for schema_indices in matching {
                retain_marker_matches(
                    self.root,
                    self.schemas,
                    schema_indices,
                    self.boundary,
                    &mut self.retained,
                    &mut self.listing,
                    package,
                    &package_name,
                    &primary_markers,
                    depth,
                )?;
            }
            return Ok(());
        }
        if !entry.file_type().is_dir() {
            return Ok(());
        }
        let package = entry.path();
        let marker_depth = self.depth(entry.path()).saturating_add(1);
        let mut package_name = None;
        if !self.has_non_stop_schema
            && self
                .retained
                .all_stop_schemas_rooted(self.stop_schema_count)
        {
            return Ok(());
        }
        for (primary_marker, schema_indices) in &self.stop_markers {
            if !schema_indices.iter().any(|index| {
                marker_depth <= self.schemas[*index].max_depth
                    && !package_has_excluded_component(
                        self.root,
                        package,
                        &self.schemas[*index].exclude,
                    )
                    && !self.retained.stop_covers(*index, self.root, package)
            }) {
                continue;
            }
            let primary_markers = resolve_marker(package, primary_marker, &mut self.listing);
            if primary_markers.is_empty() {
                continue;
            }
            let package_name =
                package_name.get_or_insert_with(|| display_relative(self.root, package));
            retain_marker_matches(
                self.root,
                self.schemas,
                schema_indices,
                self.boundary,
                &mut self.retained,
                &mut self.listing,
                package,
                package_name,
                &primary_markers,
                marker_depth,
            )?;
        }
        Ok(())
    }

    fn finish(self) -> Vec<NativeProjectMatch> {
        self.retained.finish()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared marker check keeps stop and descend traversal behavior identical"
)]
fn retain_marker_matches(
    root: &Path,
    schemas: &[NativeProjectSchema],
    schema_indices: &[usize],
    boundary: &crate::workspace::WorkspaceScan,
    retained: &mut RetainedMatches,
    listing: &mut DirectoryNames,
    package: &Path,
    package_name: &str,
    primary_markers: &[String],
    marker_depth: usize,
) -> Result<()> {
    for index in schema_indices {
        let schema = &schemas[*index];
        if marker_depth > schema.max_depth
            || package_has_excluded_component(root, package, &schema.exclude)
        {
            continue;
        }
        let primary_markers = primary_markers
            .iter()
            .filter(|marker| {
                let name = marker.rsplit('/').next().unwrap_or(marker);
                boundary.includes_native_project(&package_child(package_name, marker))
                    && !schema
                        .marker_exclude
                        .iter()
                        .any(|pattern| segment_capture(pattern, name).is_some())
                    && (schema.primary_json_pointer.is_empty()
                        || json_marker_matches(&package.join(marker), &schema.primary_json_pointer))
            })
            .cloned()
            .collect::<Vec<_>>();
        if primary_markers.is_empty() {
            continue;
        }
        // Every secondary marker must also be present. Resolving them here keeps
        // a wildcard marker's concrete path in the match, so the seed's sources
        // name the files that were actually found.
        let mut markers = primary_markers;
        let mut satisfied = true;
        for marker in schema.markers.iter().skip(1) {
            let resolved = resolve_marker(package, marker, listing);
            if resolved.is_empty() {
                satisfied = false;
                break;
            }
            markers.extend(resolved);
        }
        if !satisfied {
            continue;
        }
        markers.dedup();
        retained.insert(root, *index, schema, package_name, markers)?;
    }
    Ok(())
}

fn package_child(package: &str, child: &str) -> String {
    if package.is_empty() {
        child.to_string()
    } else {
        format!("{package}/{child}")
    }
}

fn json_marker_matches(path: &Path, pointer: &str) -> bool {
    const MAX_MARKER_BYTES: u64 = 1024 * 1024;
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > MAX_MARKER_BYTES {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    file.take(MAX_MARKER_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes.len() as u64 <= MAX_MARKER_BYTES
        && serde_json::from_slice::<serde_json::Value>(&bytes)
            .is_ok_and(|value| value.pointer(pointer).is_some_and(|entry| !entry.is_null()))
}

/// Expand one marker against a package directory and return every package-
/// relative path it matches, sorted for a stable graph. A literal marker
/// resolves to itself when it is a file. A marker with wildcard segments, such
/// as `*.xcodeproj/project.pbxproj`, resolves to each existing file whose
/// names match the segments' literal parts.
fn resolve_marker(package: &Path, marker: &str, listing: &mut DirectoryNames) -> Vec<String> {
    if !marker.contains('/') && !marker_is_pattern(marker) {
        return if is_primary_marker(&package.join(marker)) {
            vec![marker.to_owned()]
        } else {
            Vec::new()
        };
    }

    let mut resolved = vec![(package.to_path_buf(), String::new())];
    for segment in marker.split('/') {
        let mut next = Vec::new();
        for (directory, relative) in resolved {
            if !marker_is_pattern(segment) {
                next.push((directory.join(segment), join_relative(&relative, segment)));
                continue;
            }
            for name in listing.of(&directory) {
                if segment_capture(segment, name).is_some() {
                    next.push((directory.join(name), join_relative(&relative, name)));
                }
            }
        }
        resolved = next;
        if resolved.is_empty() {
            return Vec::new();
        }
    }
    let mut matched = resolved
        .into_iter()
        .filter(|(path, _)| is_primary_marker(path))
        .map(|(_, relative)| relative)
        .collect::<Vec<_>>();
    matched.sort_unstable();
    matched.dedup();
    matched
}

/// The visible names in the directory a scan last listed, sorted. Every
/// pattern marker of every schema is matched against the directory the walk
/// is visiting, so the scan lists it once instead of once per marker.
#[derive(Default)]
struct DirectoryNames {
    directory: PathBuf,
    names: Vec<String>,
    listed: bool,
}

impl DirectoryNames {
    fn of(&mut self, directory: &Path) -> &[String] {
        if !self.listed || self.directory != directory {
            self.names.clear();
            if let Ok(entries) = std::fs::read_dir(directory) {
                self.names.extend(
                    entries
                        .flatten()
                        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                        .filter(|name| !name.starts_with('.')),
                );
            }
            self.names.sort_unstable();
            self.directory = directory.to_path_buf();
            self.listed = true;
        }
        &self.names
    }
}

fn join_relative(prefix: &str, segment: &str) -> String {
    if prefix.is_empty() {
        segment.to_string()
    } else {
        format!("{prefix}/{segment}")
    }
}

fn is_primary_marker(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn package_has_excluded_component(root: &Path, package: &Path, excluded: &[String]) -> bool {
    package
        .strip_prefix(root)
        .unwrap_or(package)
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .any(|name| excluded.iter().any(|excluded| excluded == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(name: &str, marker: &str, exclude: &[&str]) -> NativeProjectSchema {
        NativeProjectSchema {
            name: name.to_string(),
            docs: String::new(),
            markers: vec![marker.to_string()],
            marker_exclude: Vec::new(),
            primary_json_pointer: String::new(),
            target_name: name.to_string(),
            target_kind: format!("{name}_workspace"),
            inputs: Vec::new(),
            exclude: exclude.iter().map(|value| (*value).to_string()).collect(),
            input_exclude: Vec::new(),
            export_roots: Vec::new(),
            export_workspace: false,
            export_manifest_filter: None,
            export_filtered_manifests: Vec::new(),
            on_match: "descend".to_string(),
            max_depth: 16,
            requires_tools: Vec::new(),
            owns_descendants: false,
            owned_descendant_dirs: Vec::new(),
            workspace_markers: Vec::new(),
            enclosing_on_demand: false,
            members: Vec::new(),
            claimed_by: Vec::new(),
            package_claimed_by: Vec::new(),
            manifests: Vec::new(),
        }
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn json_marker_pointer_only_matches_present_non_null_values_in_bounded_json() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("marker.json");
        for (text, expected) in [
            (r#"{"a/b":{"~key":false}}"#, true),
            (r#"{"a/b":{"~key":null}}"#, false),
            (r#"{"a/b":{}}"#, false),
            (r#"{"a/b":{"~key":false}} trailing"#, false),
        ] {
            write(&path, text);
            assert_eq!(json_marker_matches(&path, "/a~1b/~0key"), expected);
        }
        write(&path, r#"{"a/b":{"~key":false}}"#);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .set_len(1024 * 1024 + 1)
            .unwrap();
        assert!(!json_marker_matches(&path, "/a~1b/~0key"));
    }

    #[test]
    fn prunes_workspace_boundaries_before_descending() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            r#"workspace(
    exclude = ["apps/excluded/**"],
    projects = ["apps/*"],
)
"#,
        );
        write(&temporary.path().join("apps/keep/native.project"), "native");
        write(
            &temporary.path().join("apps/keep/secondary.project"),
            "secondary",
        );
        for index in 0..200 {
            write(
                &temporary
                    .path()
                    .join(format!("unrelated/branch-{index}/native.project")),
                "unrelated",
            );
            write(
                &temporary
                    .path()
                    .join(format!("apps/excluded/branch-{index}/secondary.project")),
                "excluded",
            );
        }
        let schemas = vec![
            schema("native", "native.project", &[]),
            schema("secondary", "secondary.project", &[]),
        ];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, visited_entries) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(
            matches
                .iter()
                .map(|matched| (matched.native_project.as_str(), matched.package.as_str()))
                .collect::<Vec<_>>(),
            vec![("native", "apps/keep"), ("secondary", "apps/keep")]
        );
        assert!(
            visited_entries <= 8,
            "bounded discovery visited {visited_entries} entries"
        );
    }

    #[test]
    fn a_match_names_the_directories_of_its_members() {
        let temporary = tempfile::tempdir().unwrap();
        for package in ["apps/a", "apps/b/deep", "apps/excluded", "tools"] {
            write(&temporary.path().join(package).join("native.project"), "");
            write(&temporary.path().join(package).join("other.project"), "");
        }
        write(
            &temporary.path().join("struo.star"),
            "workspace(exclude = [\"apps/excluded\"])\n",
        );
        let schemas = vec![
            NativeProjectSchema {
                members: vec!["apps/*".to_string()],
                ..schema("native", "native.project", &[])
            },
            schema("other", "other.project", &[]),
        ];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let packages = || {
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary)
                .unwrap()
                .0
                .into_iter()
                .map(|matched| (matched.native_project, matched.package))
                .collect::<Vec<_>>()
        };

        assert!(packages().is_empty());
        write(&temporary.path().join("native.project"), "");
        assert_eq!(
            packages(),
            [("native", ""), ("native", "apps/a")]
                .map(|(project, package)| (project.to_string(), package.to_string()))
        );
    }

    #[test]
    fn preserves_schema_specific_exclusions() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        );
        write(&temporary.path().join("vendor/native.project"), "native");
        write(
            &temporary.path().join("vendor/secondary.project"),
            "secondary",
        );
        let schemas = vec![
            schema("native", "native.project", &["vendor"]),
            schema("secondary", "secondary.project", &[]),
        ];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].native_project, "secondary");
        assert_eq!(matches[0].package, "vendor");
    }

    #[test]
    fn owning_projects_still_suppress_cross_kind_descendants_but_not_same_package() {
        // A Bazel workspace at the repo root owns everything beneath it, so a
        // nested Package.swift inside `examples/demo` is claimed by the root
        // (it is not a standalone Swift package the user should surface as its
        // own seed). A Cargo.toml at the same root as the Bazel workspace is
        // still surfaced as its own seed, because they live at the same
        // package and the user should be able to select the ecosystem they
        // mean when both live at the workspace root.
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        );
        write(&temporary.path().join("WORKSPACE"), "workspace");
        write(&temporary.path().join("Cargo.toml"), "[workspace]");
        write(
            &temporary.path().join("examples/demo/Package.swift"),
            "// swift-tools-version: 6.0",
        );
        let mut owner = schema("bazel", "WORKSPACE", &[]);
        owner.owns_descendants = true;
        let schemas = vec![
            owner,
            schema("cargo", "Cargo.toml", &[]),
            schema("swift", "Package.swift", &[]),
        ];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(
            matches
                .iter()
                .map(|matched| (matched.native_project.as_str(), matched.package.as_str()))
                .collect::<Vec<_>>(),
            vec![("bazel", ""), ("cargo", "")]
        );
    }

    #[test]
    fn owning_projects_still_suppress_same_kind_descendants() {
        let temporary = tempfile::tempdir().unwrap();
        write(&temporary.path().join("WORKSPACE"), "workspace");
        write(&temporary.path().join("nested/WORKSPACE"), "nested");
        write(&temporary.path().join("nested/deeper/WORKSPACE"), "deeper");
        let mut owner = schema("bazel", "WORKSPACE", &[]);
        owner.owns_descendants = true;
        let schemas = vec![owner];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].native_project, "bazel");
        assert!(matches[0].package.is_empty());
    }

    #[test]
    fn ownership_folds_multiple_declarations_that_lower_to_one_kind() {
        // Bazel is registered as three separate `native_project` declarations
        // (MODULE.bazel, WORKSPACE, WORKSPACE.bazel) that all lower to
        // `bazel_workspace`. Discovery must treat them as the same kind so a
        // repository with both a MODULE.bazel and a WORKSPACE does not surface
        // two separate seeds — the workspace still owns its nested descendants,
        // and same-kind matches at the same package collapse.
        let temporary = tempfile::tempdir().unwrap();
        write(&temporary.path().join("MODULE.bazel"), "module");
        write(&temporary.path().join("WORKSPACE"), "workspace");
        write(
            &temporary.path().join("nested/MODULE.bazel"),
            "nested module",
        );
        let mut module_schema = schema("bazel_module", "MODULE.bazel", &[]);
        module_schema.target_kind = "bazel_workspace".to_string();
        module_schema.owns_descendants = true;
        let mut workspace_schema = schema("bazel_workspace_file", "WORKSPACE", &[]);
        workspace_schema.target_kind = "bazel_workspace".to_string();
        workspace_schema.owns_descendants = true;
        let schemas = vec![module_schema, workspace_schema];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        // Both root declarations survive (same kind and same package do not
        // suppress each other), but the nested MODULE.bazel is claimed by the
        // root workspace and does not surface.
        let packages: Vec<_> = matches
            .iter()
            .map(|matched| (matched.native_project.as_str(), matched.package.as_str()))
            .collect();
        assert_eq!(
            packages,
            vec![("bazel_module", ""), ("bazel_workspace_file", "")],
            "root MODULE.bazel and WORKSPACE both survive, nested MODULE.bazel is owned by the root"
        );
    }

    #[test]
    fn same_package_matches_of_different_kinds_coexist() {
        let temporary = tempfile::tempdir().unwrap();
        write(&temporary.path().join("MODULE.bazel"), "module");
        write(&temporary.path().join("Cargo.toml"), "[package]");
        let mut owner = schema("bazel", "MODULE.bazel", &[]);
        owner.owns_descendants = true;
        let schemas = vec![owner, schema("cargo", "Cargo.toml", &[])];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(
            matches
                .iter()
                .map(|matched| (matched.native_project.as_str(), matched.package.as_str()))
                .collect::<Vec<_>>(),
            vec![("bazel", ""), ("cargo", "")]
        );
    }

    #[test]
    fn owning_projects_do_not_suppress_sibling_projects() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        );
        write(
            &temporary.path().join("apps/apple/Project.xcode"),
            "project",
        );
        write(&temporary.path().join("tools/Cargo.toml"), "[workspace]");
        let mut owner = schema("xcode", "Project.xcode", &[]);
        owner.owns_descendants = true;
        let schemas = vec![owner, schema("cargo", "Cargo.toml", &[])];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();

        let (matches, _) =
            detect_native_projects_with_schemas(temporary.path(), &schemas, &boundary).unwrap();

        assert_eq!(
            matches
                .iter()
                .map(|matched| (matched.native_project.as_str(), matched.package.as_str()))
                .collect::<Vec<_>>(),
            vec![("xcode", "apps/apple"), ("cargo", "tools")]
        );
    }

    #[test]
    fn stop_retains_only_the_shallowest_match_during_discovery() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"**\"])\n",
        );
        write(&temporary.path().join("workspace/native.project"), "native");
        for index in 0..200 {
            write(
                &temporary
                    .path()
                    .join(format!("workspace/package-{index}/native.project")),
                "nested",
            );
        }
        let mut native = schema("native", "native.project", &[]);
        native.on_match = "stop".to_string();
        native.max_depth = 4;
        let schemas = vec![native];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let root_match_bytes = 4 * 1024;
        assert!(std::mem::size_of::<NativeProjectMatch>() * 200 > root_match_bytes);

        let (matches, _) = detect_native_projects_with_limit(
            temporary.path(),
            &schemas,
            &boundary,
            root_match_bytes,
        )
        .unwrap();

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].package, "workspace");
    }

    #[test]
    fn stop_membership_detects_marker_addition_removal_and_case_only_rename() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"project\"])\n",
        );
        let root = temporary.path();
        let package = root.join("project");
        std::fs::create_dir(&package).unwrap();
        let mut native = schema("native", "Marker0", &[]);
        native.on_match = "stop".to_string();
        let schemas = [native];
        let boundary = crate::workspace::load_workspace_scan(root).unwrap();
        let discover = || {
            detect_native_projects_with_schemas(root, &schemas, &boundary)
                .unwrap()
                .0
        };
        let snapshot = || {
            let mut loading = crate::loading::LoadingInputs::default();
            loading
                .record_native_projects(root, &boundary, &schemas, &discover())
                .unwrap();
            loading
        };
        let missing = snapshot();
        let marker = package.join("Marker0");
        write(&marker, "manifest");
        assert!(missing.validate_current().is_err());
        assert_eq!(discover().len(), 1);

        let present = snapshot();
        let renamed = package.join("marker0");
        std::fs::rename(&marker, &renamed).unwrap();
        if marker.is_file() {
            present.validate_current().unwrap();
            let matches = discover();
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].markers, ["Marker0"]);
        } else {
            assert!(present.validate_current().is_err());
            assert!(discover().is_empty());
        }
        std::fs::remove_file(renamed).unwrap();
        assert!(present.validate_current().is_err());
        missing.validate_current().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn stop_marker_follows_intermediate_symlinks_but_not_final_symlinks() {
        use std::os::unix::fs::symlink;

        let temporary = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let root = temporary.path();
        write(&external.path().join("Manifest"), "manifest");
        symlink(external.path(), root.join("linked")).unwrap();
        symlink(external.path().join("Manifest"), root.join("Marker0")).unwrap();
        let mut native = schema("native", "Marker0", &[]);
        native.on_match = "stop".to_string();
        let mut nested = schema("nested", "linked/Manifest", &[]);
        nested.on_match = "stop".to_string();
        let schemas = [native, nested, schema("descend", "Manifest", &[])];
        let boundary = crate::workspace::load_workspace_scan(root).unwrap();
        let (matches, _) = detect_native_projects_with_schemas(root, &schemas, &boundary).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].native_project, "nested");
        assert!(matches[0].package.is_empty());
    }

    #[test]
    fn descend_fails_before_retained_matches_exceed_the_limit() {
        let temporary = tempfile::tempdir().unwrap();
        write(
            &temporary.path().join("struo.star"),
            "workspace(projects = [\"projects/*\"])\n",
        );
        for index in 0..20 {
            write(
                &temporary
                    .path()
                    .join(format!("projects/project-{index}/native.project")),
                "native",
            );
        }
        let schemas = vec![schema("native", "native.project", &[])];
        let boundary = crate::workspace::load_workspace_scan(temporary.path()).unwrap();
        let one_match_limit = 256;

        let error = detect_native_projects_with_limit(
            temporary.path(),
            &schemas,
            &boundary,
            one_match_limit,
        )
        .unwrap_err();

        assert!(error
            .to_string()
            .contains("native project discovery exceeded its"));
        assert!(error.to_string().contains("retained-result limit"));
    }
}
