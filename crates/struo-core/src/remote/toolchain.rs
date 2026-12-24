//! Running guarded commands on workers that Struo supervises.
//!
//! A worker runs the guard built for its own platform, which Struo uploads
//! with the action. Path-dependent actions run only where the executor's
//! `toolchain_roots` property says the roots are installed: the first group
//! that names every root the action locates is applied to the manifest, so
//! the guard accepts only those paths. The pinned paths are part of the
//! action key, so each group has its own cache entries and is looked up
//! before placement. When the guard rejects a group's worker with
//! `toolchain_unavailable`, the action is keyed again with the next group
//! that covers it, and the rejected group is skipped for the rest of the
//! invocation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use struo_cas::CacheProvider;

use crate::toolchain_guard::{DigestRequest, Manifest, Marker, MeasuredRoot, Root};
use crate::{Error, Executor, RemoteExecution, Result};

/// Root-path groups: instance name, then root name, then absolute path.
type Group = BTreeMap<String, BTreeMap<String, String>>;

fn groups(remote: &RemoteExecution) -> Result<Vec<Group>> {
    match remote.properties.get("toolchain_roots") {
        None => Ok(Vec::new()),
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| Error::ToolchainGuardUnavailable {
            reason: format!(
                "infrastructure `{}` has an invalid toolchain_roots property; declare a list of tables that map each instance's roots to absolute paths",
                remote.provider
            ),
        }),
    }
}

fn located(manifest: &Manifest) -> impl Iterator<Item = &Root> {
    manifest.roots.iter().filter(|root| root.within.is_none())
}

/// The path `group` declares for `root`, when it is absolute.
fn declared<'a>(group: &'a Group, root: &Root) -> Option<&'a String> {
    group
        .get(&root.instance)
        .and_then(|roots| roots.get(&root.root))
        .filter(|path| path.starts_with('/'))
}

/// The groups that cover every located root of `manifest`, in declared order.
fn covering<'a>(groups: &'a [Group], manifest: &Manifest) -> Vec<&'a Group> {
    groups
        .iter()
        .filter(|group| located(manifest).all(|root| declared(group, root).is_some()))
        .collect()
}

fn pin(manifest: &Manifest, group: &Group) -> Manifest {
    let mut placed = manifest.clone();
    for root in placed.roots.iter_mut().filter(|root| root.within.is_none()) {
        let path = declared(group, root).expect("the group covers the root");
        root.candidates = crate::toolchain_guard::literal_candidate(Path::new(path))
            .into_iter()
            .collect();
        root.env = None;
        root.verified.clear();
    }
    placed
}

/// Whether `manifest` is already pinned to one of `groups`.
fn is_placed(groups: &[Group], manifest: &Manifest) -> bool {
    covering(groups, manifest)
        .into_iter()
        .any(|group| pin(manifest, group) == *manifest)
}

/// Placements already rejected in this invocation, by binding and pinned
/// paths.
fn excluded() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static EXCLUDED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    EXCLUDED.get_or_init(Default::default)
}

fn placement_key(remote: &RemoteExecution, manifest: &Manifest) -> String {
    let paths: Vec<_> = located(manifest)
        .map(|root| (&root.instance, &root.root, &root.candidates))
        .collect();
    serde_json::to_string(&(remote, paths)).unwrap_or_default()
}

fn is_excluded(remote: &RemoteExecution, manifest: &Manifest) -> bool {
    excluded()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&placement_key(remote, manifest))
}

/// Start a new invocation in a process that serves several, such as an MCP
/// server: forget rejected placements, restore the infrastructure retry
/// budget, and close every circuit breaker.
pub fn start_invocation() {
    excluded()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    super::infrastructure::supervision().reset();
}

fn rejected_everywhere(remote: &RemoteExecution) -> Error {
    Error::ToolchainGuard {
        code: crate::toolchain_guard::MarkerCode::ToolchainUnavailable.as_str(),
        message: format!(
            "every placement of this action on infrastructure `{}` was rejected earlier in this run because its workers' toolchain does not match the facts; refresh the facts or install the toolchain",
            remote.provider
        ),
    }
}

/// The ways `action` can run, in the order to try them.
///
/// A guarded command bound to an executor that declares `toolchain_roots`
/// gets one action per root-path group that covers its located roots, each
/// with its manifest pinned to that group's paths, so each placement has its
/// own key and is looked up in the cache before it is placed. Groups this
/// invocation already rejected are left out, and so is every later one when
/// no group remains. A relocatable action no group covers runs unpinned
/// until its executor rejects it once. Every other action, including one
/// already pinned, is returned unchanged.
pub fn toolchain_placements(action: &crate::Action) -> Result<Vec<crate::Action>> {
    let crate::Action::RunCommand {
        remote: Some(remote),
        toolchain_guard: Some(manifest),
        ..
    } = action
    else {
        return Ok(vec![action.clone()]);
    };
    if Executor::from_binding(remote)? == Executor::Local {
        return Ok(vec![action.clone()]);
    }
    let groups = groups(remote)?;
    if is_placed(&groups, manifest) {
        return Ok(vec![action.clone()]);
    }
    let covering = covering(&groups, manifest);
    if covering.is_empty() {
        if manifest.relocatable {
            if is_excluded(remote, manifest) {
                return Err(rejected_everywhere(remote));
            }
            return Ok(vec![action.clone()]);
        }
        let wanted: Vec<_> = located(manifest)
            .map(|root| format!("`{}.{}`", root.instance, root.root))
            .collect();
        return Err(Error::ToolchainGuardUnavailable {
            reason: format!(
                "infrastructure `{}` declares no toolchain_roots group with {}; add one that names where its workers install them, or mark the action relocatable",
                remote.provider,
                wanted.join(", ")
            ),
        });
    }
    let placements: Vec<_> = covering
        .into_iter()
        .map(|group| pin(manifest, group))
        .filter(|placed| !is_excluded(remote, placed))
        .map(|placed| {
            let mut action = action.clone();
            if let crate::Action::RunCommand {
                toolchain_guard, ..
            } = &mut action
            {
                *toolchain_guard = Some(Box::new(placed));
            }
            action
        })
        .collect();
    if placements.is_empty() {
        return Err(rejected_everywhere(remote));
    }
    Ok(placements)
}

/// Record that `action`'s placement failed with `toolchain_unavailable`, so
/// later actions in this invocation skip its group. Workers of one placement
/// share an image, so one rejection rules out the group.
pub fn exclude_toolchain_placement(action: &crate::Action) {
    if let crate::Action::RunCommand {
        remote: Some(remote),
        toolchain_guard: Some(manifest),
        ..
    } = action
    {
        excluded()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(placement_key(remote, manifest));
    }
}

/// Run `run` over each placement of `action` until one does not fail with
/// `toolchain_unavailable`. When every placement fails that way, the error
/// lists each group's rejection.
pub(crate) async fn run_placed<T, F, Fut>(action: &crate::Action, mut run: F) -> Result<T>
where
    F: FnMut(crate::Action) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let mut rejected = Vec::new();
    for placed in toolchain_placements(action)? {
        match run(placed.clone()).await {
            Err(error) if error.is_toolchain_unavailable() => {
                exclude_toolchain_placement(&placed);
                rejected.push(error.to_string());
            }
            outcome => return outcome,
        }
    }
    Err(Error::ToolchainGuard {
        code: crate::toolchain_guard::MarkerCode::ToolchainUnavailable.as_str(),
        message: format!(
            "no toolchain_roots group has a matching toolchain: {}",
            rejected.join("; ")
        ),
    })
}

/// The manifest a worker checks: `manifest` when the client already pinned
/// it to a group, else pinned to the first group that covers it.
pub(super) fn place(remote: &RemoteExecution, manifest: &Manifest) -> Result<Manifest> {
    let groups = groups(remote)?;
    if is_placed(&groups, manifest) {
        return Ok(manifest.clone());
    }
    match covering(&groups, manifest).first() {
        Some(group) => Ok(pin(manifest, group)),
        None if manifest.relocatable => Ok(manifest.clone()),
        None => Err(Error::ToolchainGuardUnavailable {
            reason: format!(
                "infrastructure `{}` declares no toolchain_roots group with {}; add one that names where its workers install them, or mark the action relocatable",
                remote.provider,
                located(manifest)
                    .map(|root| format!("`{}.{}`", root.instance, root.root))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }),
    }
}

/// The toolchain guard running on one worker of an executor, kept for
/// several calls so each answer describes the same machine.
///
/// Only executors whose commands Struo supervises offer one. Close the
/// session when done; it releases the worker.
pub struct GuardSession {
    session: super::tuist_sandbox::Session,
}

impl GuardSession {
    /// Claim a worker of the executor `remote` names and install the guard.
    pub fn open<'a>(
        remote: &'a RemoteExecution,
        cache: &'a CacheProvider,
    ) -> futures::future::BoxFuture<'a, Result<Self>> {
        Box::pin(async move {
            match Executor::from_binding(remote)? {
            Executor::TuistSandbox => Ok(Self {
                session: super::tuist_sandbox::Session::open(remote, cache).await?,
            }),
            other => Err(Error::ToolchainGuardUnavailable {
                reason: format!(
                    "infrastructure `{}` uses executor `{}`, whose commands Struo does not supervise, so it cannot run the toolchain guard",
                    remote.provider,
                    other.name()
                ),
            }),
        }
        })
    }

    /// The image identity the executor declares for the worker, which
    /// tells whether two workers can check each other.
    #[must_use]
    pub fn image_identity(&self) -> &str {
        self.session.identity()
    }

    /// The worker's execution platform, such as `macos-arm64`.
    #[must_use]
    pub fn platform(&self) -> &'static str {
        super::tuist_sandbox::Session::PLATFORM
    }

    /// Every candidate of every root on the worker, with the files each
    /// root reads, and no digests.
    pub fn survey<'a>(
        &'a self,
        roots: &'a [Root],
    ) -> futures::future::BoxFuture<'a, Result<Vec<MeasuredRoot>>> {
        Box::pin(async move {
            let manifest = Manifest {
                protocol: crate::toolchain_guard::PROTOCOL,
                roots: roots.to_vec(),
                ..Manifest::default()
            };
            decode(
                "survey",
                &self.session.guard("survey", &encode(&manifest)?).await?,
            )
        })
    }

    /// The evidence digest of each named installation on the worker, in
    /// order.
    pub fn digest<'a>(
        &'a self,
        installations: &'a [DigestRequest],
    ) -> futures::future::BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            decode(
                "digest",
                &self
                    .session
                    .guard("digest", &encode(&installations)?)
                    .await?,
            )
        })
    }

    /// Release the worker.
    pub fn close(self) -> futures::future::BoxFuture<'static, Result<()>> {
        Box::pin(async move { self.session.close().await })
    }
}

fn encode(value: &impl serde::Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|error| guard_error(&format!("encoding a request: {error}")))
}

fn decode<T: serde::de::DeserializeOwned>(mode: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes)
        .map_err(|error| guard_error(&format!("printed an unreadable `{mode}` answer: {error}")))
}

fn guard_error(message: &str) -> Error {
    Error::ToolchainGuard {
        code: crate::toolchain_guard::MarkerCode::ToolchainGuardError.as_str(),
        message: format!("the toolchain guard {message}"),
    }
}

/// The guard a worker runs: `STRUO_WORKER_TOOLCHAIN_GUARD`, or the one
/// installed next to the running executable under the worker's target name.
pub(super) fn worker_binary(target: &str) -> Result<PathBuf> {
    let unavailable = |reason: String| Error::ToolchainGuardUnavailable { reason };
    if let Some(path) = std::env::var_os("STRUO_WORKER_TOOLCHAIN_GUARD") {
        let path = PathBuf::from(path);
        return if path.is_absolute() && path.is_file() {
            Ok(path)
        } else {
            Err(unavailable(format!(
                "STRUO_WORKER_TOOLCHAIN_GUARD names `{}`, which is not an absolute path to a file",
                path.display()
            )))
        };
    }
    let exe = struo_host_tree::program::code()
        .map_err(|error| unavailable(format!("cannot find the running executable: {error}")))?;
    exe.parent()
        .and_then(|dir| installed_worker_binary(dir, target))
        .ok_or_else(|| {
            unavailable(format!(
                "`struo-toolchain-guard-{target}` is not installed next to `{}`; install it from the same Struo release, or set STRUO_WORKER_TOOLCHAIN_GUARD to its path",
                exe.display()
            ))
        })
}

/// The worker guard in `dir`. A worker on this host's target runs the guard
/// installed for this host, which a release archive ships under its plain name.
fn installed_worker_binary(dir: &Path, target: &str) -> Option<PathBuf> {
    let named = dir.join(format!("struo-toolchain-guard-{target}"));
    if named.is_file() {
        return Some(named);
    }
    let host = dir.join(format!(
        "struo-toolchain-guard{}",
        std::env::consts::EXE_SUFFIX
    ));
    (host_target() == Some(target) && host.is_file()).then_some(host)
}

/// The release target triple this executable was built for.
fn host_target() -> Option<&'static str> {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("aarch64", "macos") => Some("aarch64-apple-darwin"),
        ("x86_64", "macos") => Some("x86_64-apple-darwin"),
        ("aarch64", "linux") => Some("aarch64-unknown-linux-gnu"),
        ("x86_64", "linux") => Some("x86_64-unknown-linux-gnu"),
        ("x86_64", "windows") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

/// The guard's verdict from the marker a worker wrote, if any.
pub(super) fn verdict(marker: &[u8]) -> Result<()> {
    let marker: Marker = serde_json::from_slice(marker).map_err(|error| Error::ToolchainGuard {
        code: crate::toolchain_guard::MarkerCode::ToolchainGuardError.as_str(),
        message: format!("the toolchain guard wrote an unreadable marker: {error}"),
    })?;
    Err(Error::ToolchainGuard {
        code: marker.code.as_str(),
        message: crate::execute::describe_marker(&marker),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolchain_guard::{Root, Within};

    fn root(instance: &str, name: &str, within: Option<&str>) -> Root {
        serde_json::from_value(serde_json::json!({
            "instance": instance,
            "root": name,
            "env": "COMPILER_HOME",
            "candidates": ["/opt/compiler-*"],
            "entries": [],
            "within": within.map(|parent| Within { root: parent.into(), path: "lib".into() }),
        }))
        .unwrap()
    }

    fn manifest(relocatable: bool) -> Manifest {
        Manifest {
            protocol: crate::toolchain_guard::PROTOCOL,
            roots: vec![
                root("compiler-12", "home", None),
                root("compiler-12", "lib", Some("home")),
            ],
            relocatable,
            ..Manifest::default()
        }
    }

    fn remote(groups: serde_json::Value) -> RemoteExecution {
        let mut remote = RemoteExecution::provider("pool");
        remote.properties.insert("toolchain_roots".into(), groups);
        remote
    }

    #[test]
    fn the_first_group_with_every_located_root_pins_it() {
        let remote = remote(serde_json::json!([
            {"compiler-11": {"home": "/opt/a"}},
            {"compiler-12": {"home": "/opt/b"}},
            {"compiler-12": {"home": "/opt/c"}},
        ]));
        let placed = place(&remote, &manifest(false)).unwrap();
        assert_eq!(placed.roots[0].candidates, ["/opt/b"]);
        assert_eq!(placed.roots[0].env, None);
        assert_eq!(placed.roots[1].candidates, ["/opt/compiler-*"]);
    }

    #[test]
    fn a_worker_on_this_hosts_target_runs_the_hosts_guard() {
        let host = host_target().expect("tests run on a release target");
        let other = if host == "aarch64-apple-darwin" {
            "x86_64-unknown-linux-gnu"
        } else {
            "aarch64-apple-darwin"
        };
        let dir = tempfile::TempDir::new().unwrap();
        let plain = dir.path().join(format!(
            "struo-toolchain-guard{}",
            std::env::consts::EXE_SUFFIX
        ));
        std::fs::write(&plain, "host guard").unwrap();
        assert_eq!(installed_worker_binary(dir.path(), host), Some(plain));
        assert_eq!(installed_worker_binary(dir.path(), other), None);

        let named = dir.path().join(format!("struo-toolchain-guard-{other}"));
        std::fs::write(&named, "worker guard").unwrap();
        assert_eq!(installed_worker_binary(dir.path(), other), Some(named));
    }

    #[test]
    fn group_paths_name_one_installation_even_with_pattern_characters() {
        let remote = remote(serde_json::json!([{"compiler-12": {"home": "/opt/compiler [beta]"}}]));
        let placed = place(&remote, &manifest(false)).unwrap();
        assert_eq!(placed.roots[0].candidates, ["/opt/compiler [[]beta[]]"]);
    }

    #[test]
    fn a_relocatable_action_its_executor_rejected_is_not_placed_again_in_the_invocation() {
        let mut remote = RemoteExecution::provider("relocatable-rejection");
        remote.executor = Some("tuist-sandbox".into());
        let action = crate::Action::RunCommand {
            argv: vec!["true".into()],
            env: BTreeMap::default(),
            cwd: None,
            input_digest: None,
            inputs: vec![],
            outputs: vec![],
            stdout_path: None,
            stderr_path: None,
            output_symlink_mode: crate::OutputSymlinkMode::default(),
            resources: crate::ResourceRequest::default(),
            sandbox: crate::SandboxMode::default(),
            network: crate::NetworkPolicy::default(),
            timeout_ms: None,
            success_exit_codes: vec![0],
            remote: Some(Box::new(remote)),
            toolchain_guard: Some(Box::new(manifest(true))),
        };
        let placements = toolchain_placements(&action).unwrap();
        assert_eq!(placements, std::slice::from_ref(&action));
        exclude_toolchain_placement(&placements[0]);
        let error = toolchain_placements(&action).unwrap_err();
        assert!(error.is_toolchain_unavailable(), "{error}");
        start_invocation();
        assert_eq!(toolchain_placements(&action).unwrap(), [action]);
    }

    #[test]
    fn a_path_dependent_action_needs_a_group_and_a_relocatable_one_does_not() {
        let remote = remote(serde_json::json!([{"compiler-11": {"home": "/opt/a"}}]));
        let error = place(&remote, &manifest(false)).unwrap_err().to_string();
        assert!(error.contains("`compiler-12.home`"), "{error}");
        assert_eq!(place(&remote, &manifest(true)).unwrap(), manifest(true));
    }
}
