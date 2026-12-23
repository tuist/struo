use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use struo_core::{ResourceLimits, WorkspacePath, Xdg};

use crate::commands::graph::ResolvedConfiguration;

#[derive(Deserialize)]
struct Environment {
    tool: String,
    producer: serde_json::Value,
    mount: PathBuf,
    path: Vec<String>,
    archives: BTreeMap<String, String>,
}

/// The build's selection.
struct Selection {
    /// `None` selects every declared target.
    requested: Option<Vec<String>>,
    /// Resolver seeds that generated a selected target, directly or through
    /// another generated seed.
    owners: Vec<String>,
    /// False when a requested target cannot load before the toolchain mount.
    complete: bool,
}

impl Selection {
    fn everything(complete: bool) -> Self {
        Self {
            requested: None,
            owners: Vec::new(),
            complete,
        }
    }
}

fn closure(
    graph: &BTreeMap<String, struo_frontend::GraphTarget>,
    start: impl IntoIterator<Item = String>,
) -> Option<BTreeSet<String>> {
    let mut pending = start.into_iter().collect::<Vec<_>>();
    let mut selected = BTreeSet::new();
    while let Some(id) = pending.pop() {
        let target = graph.get(&id)?;
        if selected.insert(id) {
            pending.extend(
                target
                    .deps
                    .iter()
                    .chain(target.dependency_edges.values().flatten())
                    .chain(target.definition_ids())
                    .cloned(),
            );
        }
    }
    Some(selected)
}

// Resolve available projects first. A missing edge may belong to a resolver
// that cannot enumerate its targets until the toolchain is mounted.
fn selection(
    workspace: &Path,
    target: Option<&str>,
    configuration: &ResolvedConfiguration,
) -> Result<Selection> {
    let Some(target) = target else {
        return Ok(Selection::everything(true));
    };
    let graph = configuration
        .load_graph(workspace)?
        .into_iter()
        .map(|target| (target.label.id.clone(), target))
        .collect::<BTreeMap<_, _>>();
    let Some(selected) = closure(&graph, [super::resolve_target_arg(workspace, target)?]) else {
        return Ok(Selection::everything(false));
    };
    // Each selected target names the seed that generated it, and that seed may
    // itself come from another resolver.
    let mut owners = BTreeSet::new();
    for id in &selected {
        let mut owner = graph.get(id).and_then(|target| target.generated_by.clone());
        while let Some(id) = owner {
            if !owners.insert(id.clone()) {
                break;
            }
            owner = graph
                .get(&id)
                .and_then(|target| target.generated_by.clone());
        }
    }
    let owners = owners.into_iter().collect();
    Ok(Selection {
        requested: Some(selected.into_iter().collect()),
        owners,
        complete: true,
    })
}

/// Variables the outer process sets for the process it relaunches inside the
/// toolchain mount. They are removed at startup and restored only after the
/// relaunched process confirms the mount they describe, so a value inherited
/// from anywhere else never reaches graph loading.
const RELAUNCH_VARIABLES: [&str; 4] = [
    "STRUO_BOOTSTRAP_ENVIRONMENT",
    "STRUO_BOOTSTRAP_PATH",
    "STRUO_BOOTSTRAP_TOOL",
    "STRUO_BOOTSTRAP_CONTROL",
];

static INHERITED: std::sync::OnceLock<BTreeMap<&'static str, std::ffi::OsString>> =
    std::sync::OnceLock::new();

/// Remove the relaunch variables before any thread starts.
pub(crate) fn take_inherited() {
    let mut inherited = BTreeMap::new();
    for name in RELAUNCH_VARIABLES {
        if let Some(value) = std::env::var_os(name) {
            std::env::remove_var(name);
            inherited.insert(name, value);
        }
    }
    let _ = INHERITED.set(inherited);
}

fn inherited(name: &str) -> Option<&'static std::ffi::OsString> {
    INHERITED.get().and_then(|values| values.get(name))
}

fn plan(workspace: &Path, declared: &str, selection: Selection) -> Result<Option<Environment>> {
    let value = struo_frontend::analysis::AnalysisEngine::bootstrap_environment(
        workspace,
        declared,
        selection.requested,
        selection.owners,
        selection.complete,
    )?;
    Ok((!value.is_null())
        .then(|| serde_json::from_value(value))
        .transpose()?)
}

struct Mount {
    id: String,
    install: PathBuf,
    tree: PathBuf,
    path: std::ffi::OsString,
}

fn mount(xdg: &Xdg, plan: &Environment) -> Result<Mount> {
    let id = struo_cas::Digest::of_bytes(&serde_json::to_vec(&plan.archives)?).to_hex();
    let install = xdg.struo_toolchains().join("environments").join(&id);
    let tree = install.join("root");
    let path = std::env::join_paths(plan.path.iter().map(|bin| plan.mount.join(bin)))?;
    Ok(Mount {
        id,
        install,
        tree,
        path,
    })
}

fn toolchain_failure(message: &str, repair: &str) -> anyhow::Error {
    anyhow::anyhow!(struo_frontend::analysis::AnalysisFailure {
        diagnostic: struo_frontend::Diagnostic::new("required_tool_not_found", message)
            .with_attribute("toolchain")
            .with_repair(repair),
    })
}

/// Check, inside the mount, that the build selects the toolchain mounted for it.
fn confirm_relaunch(
    workspace: &Path,
    xdg: &Xdg,
    target: Option<&str>,
    configuration: &ResolvedConfiguration,
    declared: &str,
    id: &str,
) -> Result<()> {
    // Report before loading the graph, so the outer process forwards a
    // signal at once instead of holding it until the run starts.
    #[cfg(target_os = "linux")]
    crate::termination::terminate_with_parent();
    if let Some(control) = inherited("STRUO_BOOTSTRAP_CONTROL") {
        fs::write(control, std::process::id().to_string())?;
    }
    // Inside the mount every target loads, so check the build's real
    // closure rather than the partial one the outer process could see.
    let selected = selection(workspace, target, configuration)?;
    let checked = plan(workspace, declared, selected)?;
    if checked
        .map(|checked| mount(xdg, &checked))
        .transpose()?
        .is_none_or(|checked| checked.id != id)
    {
        return Err(toolchain_failure(
            "This build selects a different toolchain than the one mounted for it.",
            "Build targets whose Cargo workspaces declare the same toolchain together, and build the others separately.",
        ));
    }
    Ok(())
}

pub(super) async fn prepare(
    workspace: &Path,
    xdg: &Xdg,
    target: Option<&str>,
    configuration: &ResolvedConfiguration,
    limits: &ResourceLimits,
) -> Result<()> {
    let declared = struo_frontend::load_declared_targets(workspace)?;
    if !declared
        .iter()
        .any(|target| target.typed_attrs.contains_key("toolchain"))
    {
        return Ok(());
    }
    let declared = serde_json::to_string(&declared)?;
    if let Some(id) = relaunched(workspace, xdg, &declared)? {
        return confirm_relaunch(workspace, xdg, target, configuration, &declared, &id);
    }
    let selected = selection(workspace, target, configuration)?;
    let Some(plan) = plan(workspace, &declared, selected)? else {
        return Ok(());
    };
    ensure!(
        configuration.execution.is_none(),
        "The selected toolchain needs a private mount. Remote workers do not yet provide it."
    );
    // The mount replaces everything at its location for the whole process.
    if let Some(occupied) = plan
        .mount
        .ancestors()
        .filter(|path| path.parent().is_some())
        .find(|path| path.exists())
    {
        return Err(toolchain_failure(
            &format!(
                "The toolchain mounts at {}, which would hide {} on this host, such as an installed Nix store.",
                plan.mount.display(),
                occupied.display()
            ),
            "Remove toolchain from the Cargo workspace on this host and use an installed Rust toolchain.",
        ));
    }
    if std::env::current_exe()?.starts_with(&plan.mount) {
        return Err(toolchain_failure(
            "Struo is installed inside the toolchain's mount location, so it cannot start itself there.",
            "Install Struo outside that location, or remove toolchain from the Cargo workspace.",
        ));
    }
    check_launcher()?;
    let Mount {
        id,
        install,
        tree,
        path,
    } = mount(xdg, &plan)?;
    let cache = install
        .parent()
        .context("toolchain cache directory")?
        .to_owned();
    fs::create_dir_all(&cache)?;
    if !install.exists() {
        restore(workspace, xdg, limits, &plan, &cache, &install).await?;
    }
    ensure!(
        fs::read_to_string(install.join("stamp"))? == struo_core::tree_stat_fingerprint(&tree)?,
        "Toolchain files changed. Remove {} and retry to restore them from cache.",
        install.display()
    );
    let control = tempfile::NamedTempFile::new_in(&cache)?.into_temp_path();
    launch(&tree, &plan.mount, &path, &id, &plan.tool, control).await
}

/// Restore the toolchain's archives through the cache and unpack them into
/// `install`.
async fn restore(
    workspace: &Path,
    xdg: &Xdg,
    limits: &ResourceLimits,
    plan: &Environment,
    cache: &Path,
    install: &Path,
) -> Result<()> {
    let scratch = tempfile::tempdir_in(cache)?;
    let workspace_file = serde_json::json!({"target": [plan.producer]});
    let manifest = struo_frontend::EditableManifest::open(scratch.path(), "")?;
    let source = manifest
        .update(&toml::to_string(&workspace_file)?)
        .map_err(|diagnostics| anyhow::anyhow!("declaring the toolchain: {diagnostics:?}"))?;
    fs::write(&manifest.path, source)?;
    let provider = crate::cache_provider::resolve(workspace, xdg)?;
    let files =
        crate::commands::graph::build_bootstrap_archives(scratch.path(), &provider, limits.clone())
            .await?;
    let memory = limits.undeclared_memory_bytes();
    let _permit = struo_frontend::analysis::analysis_resource_pool()
        .acquire(struo_core::ResourceRequest::new(1, memory))
        .await;
    let stage = tempfile::tempdir_in(cache)?;
    let root = stage.path().join("root");
    fs::create_dir(&root)?;
    for (name, expected) in &plan.archives {
        let source = files
            .get(name)
            .with_context(|| format!("missing toolchain member {name}"))?;
        let archive = WorkspacePath::try_from(source.as_str())?.resolve(scratch.path());
        ensure!(
            struo_core::file_sha256_hex(&archive)? == *expected,
            "toolchain archive checksum mismatch: {name}"
        );
        struo_core::unpack_nar_member(&archive, &root.join(name), &plan.mount, memory)
            .with_context(|| format!("extracting {name}"))?;
    }
    // Fresh timestamps deliberately produce a different fingerprint on every read.
    tokio::time::sleep(struo_host_tree::SETTLE_WINDOW).await;
    fs::write(
        stage.path().join("stamp"),
        struo_core::tree_stat_fingerprint(&root)?,
    )?;
    if let Err(error) = fs::rename(stage.path(), install) {
        if !install.exists() {
            return Err(error.into());
        }
    }
    Ok(())
}

/// The environment ID when this process is the one the outer process started
/// inside the mount, after checking the mount itself. Otherwise the inherited
/// variables stay removed and graph loading never sees them.
fn relaunched(workspace: &Path, xdg: &Xdg, declared: &str) -> Result<Option<String>> {
    let Some(claimed) = inherited("STRUO_BOOTSTRAP_ENVIRONMENT") else {
        return Ok(None);
    };
    let Some(plan) = plan(workspace, declared, Selection::everything(false))? else {
        return Ok(None);
    };
    let mount = mount(xdg, &plan)?;
    if claimed.to_str() != Some(mount.id.as_str())
        || inherited("STRUO_BOOTSTRAP_TOOL").and_then(|tool| tool.to_str())
            != Some(plan.tool.as_str())
        || inherited("STRUO_BOOTSTRAP_PATH") != Some(&mount.path)
        || !same_mount(&mount.tree, &plan.mount)
    {
        return Ok(None);
    }
    for name in [
        "STRUO_BOOTSTRAP_ENVIRONMENT",
        "STRUO_BOOTSTRAP_PATH",
        "STRUO_BOOTSTRAP_TOOL",
    ] {
        if let Some(value) = inherited(name) {
            std::env::set_var(name, value);
        }
    }
    Ok(Some(mount.id))
}

#[cfg(unix)]
fn same_mount(tree: &Path, mount: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(a), Ok(b)) = (tree.metadata(), mount.metadata()) else {
        return false;
    };
    a.dev() == b.dev() && a.ino() == b.ino()
}

const LAUNCHER: &str = "/usr/bin/bwrap";

/// Fail before downloading anything when the private mount cannot start.
fn check_launcher() -> Result<()> {
    let works = std::process::Command::new(LAUNCHER)
        .args(["--dev-bind", "/", "/", "--"])
        .arg(std::env::current_exe()?)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if works {
        return Ok(());
    }
    Err(toolchain_failure(
        "The toolchain needs Bubblewrap and unprivileged user namespaces to mount privately, and this host does not provide them.",
        "Install Bubblewrap and allow unprivileged user namespaces, or remove toolchain from the Cargo workspace and use an installed Rust toolchain.",
    ))
}

/// Run this command again inside the mount and end the way it ends.
///
/// The relaunched process runs in its own process group: a terminal interrupt
/// would otherwise also reach Bubblewrap's monitor, whose death kills the
/// relaunched process before it can report a cancelled run. This process
/// forwards every termination signal to the relaunched process instead, once
/// that process has written its ID to `control`, and keeps waiting so the
/// relaunched process decides how to stop.
#[cfg(unix)]
async fn launch(
    tree: &Path,
    mount: &Path,
    path: &std::ffi::OsStr,
    id: &str,
    tool: &str,
    control: tempfile::TempPath,
) -> Result<()> {
    use std::os::unix::process::ExitStatusExt;
    let mut command = tokio::process::Command::new(LAUNCHER);
    command.args([
        "--die-with-parent",
        "--tmpfs",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
    ]);
    for entry in fs::read_dir("/")? {
        let entry = entry?;
        let location = entry.path();
        if mount.starts_with(&location) || matches!(location.to_str(), Some("/dev" | "/proc")) {
            continue;
        }
        if entry.file_type()?.is_symlink() {
            command
                .arg("--symlink")
                .arg(location.read_link()?)
                .arg(location);
        } else if entry.file_type()?.is_dir() {
            command.arg("--bind-try").arg(&location).arg(&location);
        }
    }
    let mut child = command
        .arg("--ro-bind")
        .arg(tree)
        .arg(tree)
        .arg("--ro-bind")
        .arg(tree)
        .arg(mount)
        .env("STRUO_BOOTSTRAP_PATH", path)
        .env("STRUO_BOOTSTRAP_TOOL", tool)
        .env("STRUO_BOOTSTRAP_ENVIRONMENT", id)
        .env("STRUO_BOOTSTRAP_CONTROL", &control)
        .arg("--")
        .arg(std::env::current_exe()?)
        .args(std::env::args_os().skip(1))
        .process_group(0)
        .spawn()
        .context("starting the toolchain requires Bubblewrap and user namespaces")?;
    let launcher = child.id().context("toolchain launcher exited at once")?;
    let forwarding = crate::termination::Forwarding::install(launcher);
    let mut relaunched = false;
    let status = loop {
        tokio::select! {
            status = child.wait() => break status?,
            () = tokio::time::sleep(std::time::Duration::from_millis(25)), if !relaunched => {
                if let Some(pid) = fs::read_to_string(&control)
                    .ok()
                    .and_then(|pid| pid.trim().parse().ok())
                {
                    forwarding.retarget(pid);
                    relaunched = true;
                    // Nothing reads it again, and a process killed outright
                    // never runs the cleanup at the end.
                    let _ = fs::remove_file(&control);
                }
            }
        }
    };
    drop(control);
    forwarding.finish();
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(1);
    std::process::exit(code)
}

#[cfg(not(unix))]
fn same_mount(_: &Path, _: &Path) -> bool {
    false
}

#[cfg(not(unix))]
async fn launch(
    _: &Path,
    _: &Path,
    _: &std::ffi::OsStr,
    _: &str,
    _: &str,
    _: tempfile::TempPath,
) -> Result<()> {
    anyhow::bail!("private toolchain mounts require Linux")
}
