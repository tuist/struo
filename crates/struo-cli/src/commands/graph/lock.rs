//! `struo lock`: asks each project's resolver which versions to pin and
//! writes the answers under `struo.lock/`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use struo_cas::CacheProvider;
use struo_core::{ResourceLimits, SandboxMode};
use struo_frontend::{AttrValue, ConfigurationOverrides, Target};

use super::{analysis, configuration};
use crate::cli::{Format, Output};

const LOCK_DIRECTORY: &str = "struo.lock";
const PROPOSAL_KIND: &str = "lock_proposal";
/// The table of a package that is part of the workspace and has no pin.
const MEMBER_TABLE: &str = "member";
const REQUEST_ATTRIBUTE: &str = "_lock";
const NEARBY_NAMES: usize = 5;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LockRequest {
    pub update: bool,
    pub check: bool,
    pub packages: Vec<String>,
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    ok: bool,
    projects: Vec<ProjectReport>,
}

#[derive(Serialize)]
struct ProjectReport {
    path: String,
    changed: bool,
    packages: usize,
    changes: Vec<Change>,
    notes: Vec<String>,
    #[serde(skip)]
    created: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Change {
    name: String,
    from: Vec<String>,
    to: Vec<String>,
}

/// File contents by file name, one file per package.
type Files = BTreeMap<String, String>;

struct Project {
    target: Target,
    path: String,
    /// The one file this target owns in `path`, or `None` for all of them.
    file: Option<String>,
    ecosystem: String,
    name_fold: Option<String>,
    previous: Files,
}

impl Project {
    fn owns(&self, path: &str, file: &str) -> bool {
        self.path == path && self.file.as_deref().is_none_or(|own| own == file)
    }

    /// Where the pins are, for people.
    fn location(&self) -> String {
        match &self.file {
            Some(file) => format!("{}/{file}", self.path),
            None => self.path.clone(),
        }
    }
}

pub(crate) async fn run(
    workspace: &Path,
    cache: &CacheProvider,
    output: Output,
    limits: &ResourceLimits,
    request: &LockRequest,
) -> Result<ExitCode> {
    if !request.packages.is_empty() && !request.update {
        bail!("naming packages requires --update, as in `struo lock --update serde`");
    }
    let mut resolved = configuration::resolve(workspace, &ConfigurationOverrides::default())?;
    let (mut projects, loading) = projects(workspace, &resolved)?;
    // Naming packages leaves everything else alone.
    let abandoned = if request.packages.is_empty() {
        abandoned(workspace, &projects)?
    } else {
        Vec::new()
    };
    if projects.is_empty() && abandoned.is_empty() {
        bail!("nothing here has versions that `struo lock` can pin; declare a project or tool with a lock-enabled target kind in `struo.star`");
    }
    let selected = select(&mut projects, request)?;
    resolved.native_targets = Some(
        selected
            .iter()
            .map(|index| projects[*index].target.clone())
            .collect(),
    );
    resolved.loading = loading;
    if output.format == Format::Human && !output.quiet {
        eprintln!("Resolving dependencies");
    }
    let proposals = if selected.is_empty() {
        BTreeMap::new()
    } else {
        propose(workspace, cache, limits, &resolved).await?
    };

    let mut reports = Vec::new();
    for index in selected {
        let project = &projects[index];
        let (next, notes) = proposals
            .get(&project.target.id())
            .with_context(|| format!("`{}` proposed no pins", project.target.id()))?;
        if let Some(file) = next.keys().find(|file| !project.owns(&project.path, file)) {
            bail!(
                "`{}` proposed `{file}`, but owns only `{}`",
                project.target.id(),
                project.location()
            );
        }
        let changed = project.previous != *next;
        if changed && !request.check {
            write(&workspace.join(&project.path), &project.previous, next)?;
        }
        let before = versions(&project.ecosystem, &project.path, &project.previous)?;
        let after = versions(&project.ecosystem, &project.path, next)?;
        reports.push(ProjectReport {
            path: project.location(),
            changed,
            packages: after.values().map(BTreeSet::len).sum(),
            changes: changes(&before, &after),
            notes: notes.clone(),
            created: project.previous.is_empty(),
        });
    }
    for (ecosystem, path, files) in abandoned {
        let before = versions(&ecosystem, &path, &files)?;
        if !request.check {
            write(&workspace.join(&path), &files, &Files::new())?;
        }
        reports.push(ProjectReport {
            path,
            changed: true,
            packages: 0,
            changes: changes(&before, &BTreeMap::new()),
            notes: vec!["No project uses these pins any more.".to_owned()],
            created: false,
        });
    }
    let ok = !request.check || reports.iter().all(|report| !report.changed);
    let report = Report {
        schema: "struo.lock.v1",
        ok,
        projects: reports,
    };
    match output.format {
        Format::Human => print!("{}", render(&report, request.check)),
        Format::Json | Format::Toon => {
            print!("{}", crate::render::structured(output.format, &report)?);
        }
    }
    Ok(ExitCode::from(u8::from(!ok)))
}

fn projects(
    workspace: &Path,
    resolved: &configuration::ResolvedConfiguration,
) -> Result<(Vec<Project>, struo_frontend::LoadingInputs)> {
    let ecosystems = struo_frontend::target_kind_schemas_for_workspace(workspace)?
        .into_iter()
        .filter_map(|schema| {
            Some((
                schema.kind,
                (schema.lock?, schema.lock_per_target, schema.lock_name_fold),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let (targets, loading) = resolved.workspace_targets_recorded(workspace)?;
    let mut projects = Vec::<Project>::new();
    for target in targets {
        let Some((ecosystem, per_target, name_fold)) = ecosystems.get(&target.kind) else {
            continue;
        };
        let path = [LOCK_DIRECTORY, ecosystem, &target.package]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        let file = per_target.then(|| format!("{}.toml", target.name));
        if let Some(other) = projects
            .iter()
            .find(|project| project.path == path && (project.file.is_none() || file.is_none()))
        {
            bail!(
                "`{}` and `{}` would both write `{path}`; move one to its own package",
                other.target.id(),
                target.id()
            );
        }
        let mut previous = read(&workspace.join(&path))?;
        previous.retain(|name, _| file.as_ref().is_none_or(|file| file == name));
        projects.push(Project {
            target,
            path,
            file,
            ecosystem: ecosystem.clone(),
            name_fold: name_fold.clone(),
            previous,
        });
    }
    Ok((projects, loading))
}

/// Pins that no project owns any more, as ecosystem, directory and files.
/// Only ecosystems this Struo can lock are looked at.
fn abandoned(workspace: &Path, projects: &[Project]) -> Result<Vec<(String, String, Files)>> {
    let ecosystems = struo_frontend::target_kind_schemas_for_workspace(workspace)?
        .into_iter()
        .filter_map(|schema| schema.lock)
        .collect::<BTreeSet<_>>();
    let mut found = Vec::new();
    for ecosystem in ecosystems {
        let mut pending = vec![format!("{LOCK_DIRECTORY}/{ecosystem}")];
        while let Some(path) = pending.pop() {
            let directory = workspace.join(&path);
            let entries = match std::fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).with_context(|| format!("reading `{path}`")),
            };
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    pending.push(format!("{path}/{}", entry.file_name().to_string_lossy()));
                }
            }
            let mut files = read(&directory)?;
            files.retain(|file, _| !projects.iter().any(|project| project.owns(&path, file)));
            if !files.is_empty() {
                found.push((ecosystem.clone(), path, files));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Records on each target what to do, and returns the projects to resolve.
fn select(projects: &mut [Project], request: &LockRequest) -> Result<Vec<usize>> {
    let refresh = uuid::Uuid::now_v7().to_string();
    let mut unknown = request.packages.iter().collect::<BTreeSet<_>>();
    let mut known = BTreeSet::new();
    let mut selected = Vec::new();
    for (index, project) in projects.iter_mut().enumerate() {
        let mut update = Vec::new();
        if request.update && request.packages.is_empty() {
            update.push("*".to_owned());
        }
        if !request.packages.is_empty() {
            let pinned = versions(&project.ecosystem, &project.path, &project.previous)?
                .into_keys()
                .collect::<BTreeSet<_>>();
            for package in &request.packages {
                let (name, version) = split_version(package);
                let bare = name
                    .strip_prefix(&format!("{}/", project.ecosystem))
                    .unwrap_or(name);
                let folded = project.name_fold.as_ref().map(|separators| {
                    let mut key = String::new();
                    let mut previous_separator = false;
                    for c in bare.chars() {
                        let separator = separators.contains(c);
                        if !separator {
                            key.push(c.to_ascii_lowercase());
                        } else if !previous_separator {
                            key.push(separators.chars().next().unwrap_or(c));
                        }
                        previous_separator = separator;
                    }
                    key
                });
                let key = folded.as_deref().unwrap_or(bare);
                if let Some(package_path) = pinned
                    .iter()
                    .find(|path| package_name(path) == key || package_name(path) == name)
                {
                    unknown.remove(package);
                    update.push(match version {
                        Some(version) => format!("{}@{version}", package_name(package_path)),
                        None => package_name(package_path).to_owned(),
                    });
                }
            }
            known.extend(
                pinned
                    .iter()
                    .map(|package_path| package_name(package_path).to_owned()),
            );
            if update.is_empty() {
                continue;
            }
        }
        project.target.typed_attrs.insert(
            REQUEST_ATTRIBUTE.to_owned(),
            AttrValue::Map(BTreeMap::from([
                (
                    "update".to_owned(),
                    AttrValue::List(update.into_iter().map(AttrValue::String).collect()),
                ),
                (
                    "refresh".to_owned(),
                    AttrValue::List(vec![AttrValue::String(refresh.clone())]),
                ),
            ])),
        );
        selected.push(index);
    }
    if let Some(package) = unknown.first() {
        let (name, _) = split_version(package);
        let prefix = name.chars().take(3).collect::<String>();
        let nearby = known
            .iter()
            .filter(|candidate| candidate.contains(name) || candidate.starts_with(&prefix))
            .take(NEARBY_NAMES)
            .map(|candidate| format!("`{candidate}`"))
            .collect::<Vec<_>>();
        let hint = if nearby.is_empty() {
            "add it to a manifest and run `struo lock`".to_owned()
        } else {
            format!("pinned packages with similar names: {}", nearby.join(", "))
        };
        bail!("`{name}` is not pinned under `{LOCK_DIRECTORY}`; {hint}");
    }
    Ok(selected)
}

/// Resolves every selected project and returns each one's files and notes by
/// target ID.
async fn propose(
    workspace: &Path,
    cache: &CacheProvider,
    limits: &ResourceLimits,
    resolved: &configuration::ResolvedConfiguration,
) -> Result<BTreeMap<String, (Files, Vec<String>)>> {
    let changes = analysis::known_changes(None, None);
    let session = analysis::BuildSession::load_workspace_with_configuration(
        workspace,
        cache,
        SandboxMode::Off,
        resolved,
        &changes,
    )
    .await?
    .with_resource_limits(limits.clone());
    let mut owners = BTreeMap::new();
    for owner in resolved.native_targets.iter().flatten() {
        let owner = owner.id();
        if let Some(diagnostic) = session.target(&owner)?.diagnostics.first() {
            bail!("{}: {}", diagnostic.code, diagnostic.message);
        }
        for dependency in &session.target(&owner)?.deps {
            if session.target(dependency)?.kind == PROPOSAL_KIND {
                owners.insert(dependency.clone(), owner.clone());
            }
        }
    }
    let roots = owners.keys().cloned().collect::<Vec<_>>();
    let mut proposals = BTreeMap::new();
    if roots.is_empty() {
        return Ok(proposals);
    }
    for (target, outcome) in session.build_bare_roots(LOCK_DIRECTORY, &roots).await? {
        let (Some(owner), Some(outcome)) = (owners.get(&target.label.id), outcome) else {
            continue;
        };
        let path = outcome
            .provider
            .get("lock_proposal")
            .and_then(serde_json::Value::as_str)
            .with_context(|| format!("`{}` proposed no lock files", target.label.id))?;
        let files = std::fs::read(workspace.join(path))
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(serde_json::from_slice::<Files>(&bytes)?))
            .with_context(|| format!("reading `{path}`"))?;
        if let Some(name) = files.keys().find(|name| !is_lock_file(name)) {
            bail!(
                "`{}` proposed the invalid file name `{name}`",
                target.label.id
            );
        }
        let notes = outcome
            .provider
            .get("notes")
            .map(|notes| serde_json::from_value(notes.clone()))
            .transpose()?
            .unwrap_or_default();
        proposals.insert(owner.clone(), (files, notes));
    }
    Ok(proposals)
}

fn is_lock_file(name: &str) -> bool {
    name.strip_suffix(".toml")
        .is_some_and(|package| !package.is_empty() && !package.starts_with('.'))
        && !name.contains(['/', '\\'])
}

/// Every pin file in `directory`. Subdirectories hold the pins of nested
/// projects, whatever they are called, and are left out.
fn read(directory: &Path) -> Result<Files> {
    let mut files = Files::new();
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(files),
        Err(error) => {
            return Err(error).with_context(|| format!("reading `{}`", directory.display()))
        }
    };
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        if let Some(name) = name.filter(|name| is_lock_file(name) && !path.is_dir()) {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading `{}`", path.display()))?;
            files.insert(name.to_owned(), text);
        }
    }
    Ok(files)
}

/// Writes the files that changed and removes those no longer proposed,
/// along with directories this leaves empty.
fn write(directory: &Path, before: &Files, after: &Files) -> Result<()> {
    if !after.is_empty() {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("creating `{}`", directory.display()))?;
    }
    for (name, content) in after {
        if before.get(name) != Some(content) {
            let path = directory.join(name);
            let temporary = path.with_extension("tmp");
            std::fs::write(&temporary, content)
                .and_then(|()| std::fs::rename(&temporary, &path))
                .with_context(|| format!("writing `{}`", path.display()))?;
        }
    }
    for name in before.keys().filter(|name| !after.contains_key(*name)) {
        let path = directory.join(name);
        std::fs::remove_file(&path).with_context(|| format!("removing `{}`", path.display()))?;
    }
    if after.is_empty() {
        for directory in directory.ancestors() {
            // Fails once a directory still holds another project's pins.
            if std::fs::remove_dir(directory).is_err() || directory.ends_with(LOCK_DIRECTORY) {
                break;
            }
        }
    }
    Ok(())
}

/// Pinned versions by `<ecosystem>/<package>`.
fn versions(
    ecosystem: &str,
    path: &str,
    files: &Files,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let mut found = BTreeMap::new();
    for (file, text) in files {
        let document = text.parse::<toml::Table>().with_context(|| {
                format!(
                    "parsing `{path}/{file}`; if it has a merge conflict, keep the tables of both sides and run `struo lock`"
                )
            })?;
        let versions = document
            .into_iter()
            .map(|(table, _)| table)
            .filter(|table| table != MEMBER_TABLE)
            .collect::<BTreeSet<_>>();
        if !versions.is_empty() {
            let package = file.trim_end_matches(".toml");
            found.insert(format!("{ecosystem}/{package}"), versions);
        }
    }
    Ok(found)
}

/// Splits `name@version`, leaving the `@` of a scoped name alone.
fn split_version(package: &str) -> (&str, Option<&str>) {
    match package.rsplit_once('@') {
        Some((name, version)) if !name.is_empty() && !version.contains('/') => {
            (name, Some(version))
        }
        _ => (package, None),
    }
}

fn package_name(package_path: &str) -> &str {
    package_path
        .split_once('/')
        .map_or(package_path, |(_, name)| name)
}

fn changes(
    before: &BTreeMap<String, BTreeSet<String>>,
    after: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<Change> {
    let none = BTreeSet::new();
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|name| {
            let before = before.get(name).unwrap_or(&none);
            let after = after.get(name).unwrap_or(&none);
            (before != after).then(|| Change {
                name: name.clone(),
                from: before.difference(after).cloned().collect(),
                to: after.difference(before).cloned().collect(),
            })
        })
        .collect()
}

fn render(report: &Report, check: bool) -> String {
    let mut lines = Vec::new();
    for project in &report.projects {
        let packages = match project.packages {
            1 => "1 package".to_owned(),
            count => format!("{count} packages"),
        };
        let status = match (project.changed, check, project.packages) {
            (false, _, _) => format!("up to date, {packages}"),
            (true, true, _) => "out of date, run `struo lock`".to_owned(),
            (true, false, 0) => "removed, nothing to pin".to_owned(),
            (true, false, _) => format!("pinned {packages}"),
        };
        lines.push(format!("{}: {status}", project.path));
        // A first lock would list every package, which its diff already shows.
        if !project.created {
            lines.extend(project.changes.iter().map(|change| {
                let name = package_name(&change.name);
                let (from, to) = (change.from.join(", "), change.to.join(", "));
                match (from.is_empty(), to.is_empty()) {
                    (true, _) => format!("  + {name} {to}"),
                    (_, true) => format!("  - {name} {from}"),
                    _ => format!("  ~ {name} {from} -> {to}"),
                }
            }));
            if project.changed && project.changes.is_empty() {
                lines.push("  no version moved".to_owned());
            }
        }
        lines.extend(project.notes.iter().map(|note| format!("  {note}")));
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_use_the_resolvers_canonical_package_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("pyproject.toml"), "[project]\nname='demo'\n").unwrap();
        let pins = root.join("struo.lock/pypi");
        std::fs::create_dir_all(&pins).unwrap();
        std::fs::write(pins.join("my-lib.toml"), "['1.0']\n").unwrap();
        let resolved = configuration::resolve(root, &ConfigurationOverrides::default()).unwrap();
        let (mut projects, _) = projects(root, &resolved).unwrap();
        for name in ["My_Lib", "pypi/My..Lib"] {
            let request = LockRequest {
                update: true,
                packages: vec![format!("{name}@2.0")],
                ..Default::default()
            };
            assert_eq!(select(&mut projects, &request).unwrap(), [0]);
            let attrs = &projects[0].target.typed_attrs[REQUEST_ATTRIBUTE];
            assert_eq!(
                serde_json::to_value(attrs).unwrap()["update"][0],
                "my-lib@2.0"
            );
        }
    }
}
