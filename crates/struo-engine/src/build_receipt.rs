mod path_fingerprint;
pub mod shared;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use struo_cas::{CacheProvider, Digest};
use struo_core::SandboxMode;
use struo_frontend::analysis::{
    inherited_environment_sha256, is_command, receipt_observation_holds, recorded_commands_hold,
    AnalysisObservations, Observation, ReceiptHostObservations,
};

use super::verb::VerbRunRecord;
use struo_session::commands::change_tracker::{ChangePosition, ChangeSnapshot};

use self::path_fingerprint::PathFingerprint;

const SCHEMA: &str = "struo.build-receipt.v11";

#[derive(Debug, Deserialize, Serialize)]
pub struct BuildReceipt {
    schema: String,
    target: String,
    sandbox: String,
    /// Content digest of the effective build configuration. Defaults to
    /// empty for receipts written before this field existed, which are
    /// always the workspace-default configuration.
    #[serde(default)]
    configuration: String,
    environment: BTreeMap<String, Option<String>>,
    #[serde(default)]
    inherited_environment_sha256: Option<String>,
    host_paths: BTreeMap<String, Option<PathFingerprint>>,
    #[serde(default)]
    allow_not_a_directory: bool,
    host_answers: AnalysisObservations,
    /// Digests of the inherited environments under which the commands in
    /// `host_answers` are known to give their recorded answers, oldest first.
    #[serde(default)]
    command_environments: Vec<String>,
    invocation_directory: PathBuf,
    source_digests: BTreeMap<String, Digest>,
    /// What this build produced, by content.
    ///
    /// A build does not wait for the platform to report the writes it just
    /// made, so the next invocation is the one told about them. This is how it
    /// recognises them as ours rather than as someone else's edit.
    #[serde(default)]
    produced: BTreeMap<String, Digest>,
    /// Outputs the build left in the cache rather than on disk because only
    /// later actions of the same target read them.
    #[serde(default)]
    deferred: BTreeSet<String>,
    /// Dependency outputs a target without actions of its own restored to
    /// disk, such as a workspace aggregate. The tracker does not watch them,
    /// so a hit compares each with the digest it was restored from.
    #[serde(default)]
    selected: BTreeMap<String, Digest>,
    /// Cache keys of the actions behind the build, so a hit can count them as
    /// used and the cache does not evict work every invocation relies on.
    #[serde(default)]
    actions: Vec<Digest>,
    /// When a hit last counted `actions` as used, in milliseconds since the
    /// Unix epoch. Kept in the receipt rather than read from its modification
    /// time, which every reconciling rewrite resets.
    #[serde(default)]
    actions_marked_unix_ms: u64,
    executable_fingerprint: PathFingerprint,
    position: ChangePosition,
    record: VerbRunRecord,
}

pub struct Observations<'a> {
    pub environment: &'a BTreeMap<String, Option<String>>,
    pub host_paths: &'a BTreeSet<OsString>,
    pub host_answers: Option<&'a ReceiptHostObservations>,
    pub source_digests: &'a BTreeMap<String, Digest>,
    pub produced: &'a BTreeMap<String, Digest>,
    pub deferred: &'a BTreeSet<String>,
    pub selected: &'a BTreeMap<String, Digest>,
    pub actions: Vec<Digest>,
}

pub fn read<'a>(
    workspace: &'a Path,
    target: &'a str,
    sandbox: SandboxMode,
    configuration_path_suffix: &'a str,
    resources: &'a std::sync::Arc<struo_core::ResourcePool>,
) -> futures::future::BoxFuture<'a, Option<BuildReceipt>> {
    Box::pin(async move {
        let path = receipt_path(workspace, target, sandbox, configuration_path_suffix);
        let (mut receipt, permit): (BuildReceipt, _) = read_path(&path, resources).await?;
        if let Some(inventory) = &mut receipt.record.dependency_inventory {
            inventory.reservation = Some(permit);
        }
        Some(receipt)
    })
}

/// Read a record within the memory budget, and the reservation it holds.
fn read_path<'a, T: serde::de::DeserializeOwned + Send + 'a>(
    path: &'a Path,
    resources: &'a std::sync::Arc<struo_core::ResourcePool>,
) -> futures::future::BoxFuture<'a, Option<(T, struo_core::ResourcePermit)>> {
    Box::pin(async move {
        use tokio::io::AsyncReadExt;

        let file = tokio::fs::File::open(path).await.ok()?;
        let length = file.metadata().await.ok()?.len();
        let reserved = length.checked_mul(16)?.checked_add(64 * 1024)?;
        if reserved > resources.limits().memory_bytes / 16 {
            return None;
        }
        let permit = resources.try_reserve_memory(reserved)?;
        let mut raw = Vec::new();
        file.take(length.checked_add(1)?)
            .read_to_end(&mut raw)
            .await
            .ok()?;
        if raw.len() as u64 != length {
            return None;
        }
        Some((serde_json::from_slice(&raw).ok()?, permit))
    })
}

pub fn position(receipt: &BuildReceipt) -> &ChangePosition {
    &receipt.position
}

pub fn load<'a>(
    cache: &'a CacheProvider,
    workspace: &'a Path,
    target: &'a str,
    sandbox: SandboxMode,
    configuration_path_suffix: &'a str,
    snapshot: Option<&'a ChangeSnapshot>,
    receipt: Option<BuildReceipt>,
) -> futures::future::BoxFuture<'a, Option<VerbRunRecord>> {
    Box::pin(async move {
        // Receipt host-path fingerprints require a reliable inode change marker.
        if !cfg!(unix) {
            return None;
        }
        let (snapshot, mut receipt) = (snapshot?, receipt?);
        if receipt.invocation_directory != std::env::current_dir().ok()? {
            return None;
        }
        let changed_environment = changed_environment(&receipt.environment);
        let miss = tracked_change(workspace, target, sandbox, snapshot, &receipt);
        let changed_host_paths = if miss.is_none() {
            changed_host_paths(workspace, &receipt)
        } else {
            Vec::new()
        };
        let miss = if miss.is_some() {
            miss
        } else if !changed_environment.is_empty() || inherited_environment_changed(&receipt) {
            Some("environment")
        } else if !changed_host_paths.is_empty() {
            Some("host path")
        } else if receipt.executable_fingerprint != executable_fingerprint()? {
            Some("executable")
        } else if receipt.record.outputs.is_empty() && receipt.selected.is_empty() {
            Some("no declared outputs")
        } else if !outputs_present(workspace, &receipt)
            || !selected_outputs_match(workspace, &receipt.selected)
        {
            Some("output")
        } else {
            None
        };
        // Last, because it is the one check that can start processes.
        let confirmed = if miss.is_none() {
            confirm_command_answers(workspace, &receipt).await
        } else {
            Ok(None)
        };
        if let Some(reason) = miss.or(confirmed.is_err().then_some("command answer")) {
            tracing::debug!(
                target,
                reason,
                changed_environment = ?changed_environment,
                changed_host_paths = ?changed_host_paths,
                "build receipt requires validation"
            );
            return None;
        }
        let path = receipt_path(workspace, target, sandbox, configuration_path_suffix);
        let mut changed = receipt.position != snapshot.position;
        if changed {
            receipt.position = snapshot.position.clone();
            receipt.source_digests.clear();
        }
        if let Ok(Some(environment)) = confirmed {
            receipt.command_environments.push(environment);
            let excess = receipt
                .command_environments
                .len()
                .saturating_sub(REMEMBERED_ENVIRONMENTS);
            receipt.command_environments.drain(..excess);
            changed = true;
        }
        let now = unix_ms(SystemTime::now());
        if marking_due(receipt.actions_marked_unix_ms, now) {
            cache
                .mark_actions_used(receipt.actions.iter().copied())
                .await;
            receipt.actions_marked_unix_ms = now;
            changed = true;
        }
        if changed {
            if let Err(error) = write_receipt(&path, &receipt).await {
                tracing::debug!(%error, target, "failed to advance reconciled build receipt");
            }
        }
        receipt.record.cache = "hit".to_string();
        tracing::debug!(
            target,
            source_generation = snapshot.position.source_generation,
            output_generation = snapshot.position.output_generation,
            "reused unchanged build receipt"
        );
        Some(receipt.record)
    })
}

#[allow(clippy::too_many_arguments)]
pub fn store_blocking(
    workspace: &Path,
    target: &str,
    sandbox: SandboxMode,
    configuration_path_suffix: &str,
    configuration_digest: Digest,
    snapshot: &ChangeSnapshot,
    observations: Observations<'_>,
    record: &VerbRunRecord,
) {
    if !cfg!(unix) {
        return;
    }
    let Some((host_answers, invocation_directory)) = observations
        .host_answers
        .filter(|host| host.answers.is_complete())
        .zip(std::env::current_dir().ok())
    else {
        clear_blocking(workspace, target, sandbox, configuration_path_suffix);
        return;
    };
    let Some(executable_fingerprint) = executable_fingerprint() else {
        return;
    };
    let mut paths = std::borrow::Cow::Borrowed(observations.host_paths);
    if host_answers.opaque_command {
        paths.to_mut().extend(
            host_answers
                .answers
                .entries()
                .iter()
                .filter_map(|observation| match observation {
                    Observation::ReadDir { path, .. } => {
                        Some(invocation_directory.join(path).into_os_string())
                    }
                    _ => None,
                }),
        );
    }
    // An opaque command can distinguish ENOTDIR from ENOENT even when a recorded answer cannot.
    let allow_not_a_directory = !host_answers.opaque_command;
    let Some(host_paths) =
        path_fingerprint::capture(&paths, allow_not_a_directory, &workspace.join(".struo"))
    else {
        tracing::debug!(
            target,
            "host path fingerprint failed; build receipt not stored"
        );
        clear_blocking(workspace, target, sandbox, configuration_path_suffix);
        return;
    };
    let receipt = BuildReceipt {
        schema: SCHEMA.to_string(),
        target: target.to_string(),
        sandbox: sandbox_key(sandbox),
        configuration: configuration_digest.to_hex(),
        environment: observations.environment.clone(),
        inherited_environment_sha256: host_answers
            .full_environment
            .then(inherited_environment_sha256),
        host_paths,
        allow_not_a_directory,
        host_answers: host_answers.answers.clone(),
        // Every command the receipt keeps was answered or asked again by the
        // build that writes it.
        command_environments: host_answers
            .answers
            .entries()
            .iter()
            .any(is_command)
            .then(inherited_environment_sha256)
            .into_iter()
            .collect(),
        invocation_directory,
        source_digests: observations.source_digests.clone(),
        produced: observations.produced.clone(),
        deferred: observations.deferred.clone(),
        selected: observations.selected.clone(),
        actions: observations.actions,
        // The build that writes the receipt just looked its actions up.
        actions_marked_unix_ms: unix_ms(SystemTime::now()),
        executable_fingerprint,
        position: snapshot.position.clone(),
        record: record.clone(),
    };
    if let Err(error) = write_receipt_blocking(
        &receipt_path(workspace, target, sandbox, configuration_path_suffix),
        &receipt,
    ) {
        tracing::debug!(%error, target, "failed to persist build receipt");
    }
}

fn clear_blocking(
    workspace: &Path,
    target: &str,
    sandbox: SandboxMode,
    configuration_path_suffix: &str,
) {
    let path = receipt_path(workspace, target, sandbox, configuration_path_suffix);
    if let Err(error) = std::fs::remove_file(&path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::debug!(%error, target, "failed to clear build receipt");
        }
    }
}

fn write_receipt_blocking(path: &Path, receipt: &BuildReceipt) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .expect("build receipt path always has a parent");
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&temporary, serde_json::to_vec(receipt)?)?;
    std::fs::rename(temporary, path)?;
    Ok(())
}

/// How often a receipt hit records its actions as used. Far finer than the
/// grace period of automatic cache collection, and coarse enough that a
/// no-op build does not stat every action of the graph each time.
const MARK_USED_INTERVAL: Duration = Duration::from_mins(10);

/// Whether a hit should count the receipt's actions as used again. A mark
/// from the future means the clock moved back, so mark rather than wait.
fn marking_due(marked_unix_ms: u64, now_unix_ms: u64) -> bool {
    now_unix_ms
        .checked_sub(marked_unix_ms)
        .is_none_or(|age| u128::from(age) >= MARK_USED_INTERVAL.as_millis())
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

pub fn clear<'a>(
    workspace: &'a Path,
    target: &'a str,
    sandbox: SandboxMode,
    configuration_path_suffix: &'a str,
) -> futures::future::BoxFuture<'a, ()> {
    Box::pin(async move {
        let path = receipt_path(workspace, target, sandbox, configuration_path_suffix);
        if let Err(error) = tokio::fs::remove_file(&path).await {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!(%error, target, "failed to clear build receipt");
            }
        }
    })
}

async fn write_receipt(path: &Path, receipt: &BuildReceipt) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .expect("build receipt path always has a parent");
    tokio::fs::create_dir_all(parent).await?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    tokio::fs::write(&temporary, serde_json::to_vec(receipt)?).await?;
    tokio::fs::rename(temporary, path).await?;
    Ok(())
}

fn receipt_path(
    workspace: &Path,
    target: &str,
    sandbox: SandboxMode,
    configuration_path_suffix: &str,
) -> PathBuf {
    // The configuration suffix is part of the hashed key so two
    // configurations of the same target never share a receipt file. The
    // workspace-default suffix is empty, so baseline receipts land at the
    // same path as before.
    let key = Digest::of_bytes(
        format!(
            "{target}{configuration_path_suffix}\0{}",
            sandbox_key(sandbox)
        )
        .as_bytes(),
    );
    workspace
        .join(".struo")
        .join("build-receipts")
        .join(format!("{key}.json"))
}

fn sandbox_key(sandbox: SandboxMode) -> String {
    format!("{sandbox:?}")
}

fn inherited_environment_changed(receipt: &BuildReceipt) -> bool {
    receipt
        .inherited_environment_sha256
        .as_ref()
        .is_some_and(|expected| *expected != inherited_environment_sha256())
}

fn outputs_present(workspace: &Path, receipt: &BuildReceipt) -> bool {
    receipt
        .record
        .outputs
        .iter()
        .filter(|output| !receipt.deferred.contains(*output))
        .all(|output| workspace.join(output).symlink_metadata().is_ok())
}

fn selected_outputs_match(workspace: &Path, selected: &BTreeMap<String, Digest>) -> bool {
    if selected.is_empty() {
        return true;
    }
    let recorded = crate::analysis::RecordedDigests::open(workspace);
    let outputs = selected.iter().collect::<Vec<_>>();
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        let checks = outputs
            .chunks(outputs.len().div_ceil(workers))
            .map(|outputs| {
                let recorded = &recorded;
                scope.spawn(move || {
                    outputs.iter().all(|(output, expected)| {
                        recorded.verify_output(workspace, output, **expected)
                    })
                })
            })
            .collect::<Vec<_>>();
        checks
            .into_iter()
            .all(|check| check.join().unwrap_or(false))
    })
}

/// How many inherited environments a receipt remembers its commands
/// answering the same under. Shells, editors and launchers each present their
/// own, and a developer moves between a handful of them.
const REMEMBERED_ENVIRONMENTS: usize = 16;

/// Check the host commands behind the receipt against the inherited
/// environment, which no declaration can enumerate.
///
/// Free under an environment the commands are already known to answer the
/// same under. Under any other they are asked again, off the async workers.
/// Returns that environment's digest for the receipt to remember when every
/// answer is unchanged, and an error when one is not.
async fn confirm_command_answers(
    workspace: &Path,
    receipt: &BuildReceipt,
) -> Result<Option<String>, ()> {
    if !receipt.host_answers.entries().iter().any(is_command) {
        return Ok(None);
    }
    let environment = inherited_environment_sha256();
    if receipt.command_environments.contains(&environment) {
        return Ok(None);
    }
    let (workspace, answers) = (workspace.to_path_buf(), receipt.host_answers.clone());
    let hold = tokio::task::spawn_blocking(move || recorded_commands_hold(&workspace, &answers))
        .await
        .unwrap_or(false);
    hold.then_some(Some(environment)).ok_or(())
}

/// The reason the tracker's account of the workspace rules the receipt out.
fn tracked_change(
    workspace: &Path,
    target: &str,
    sandbox: SandboxMode,
    snapshot: &ChangeSnapshot,
    receipt: &BuildReceipt,
) -> Option<&'static str> {
    if receipt.schema != SCHEMA {
        Some("schema")
    } else if receipt.target != target {
        Some("target")
    } else if receipt.sandbox != sandbox_key(sandbox) {
        Some("sandbox")
    } else if receipt.position.instance_id != snapshot.position.instance_id {
        Some("filesystem tracker")
    } else if receipt.position.source_generation != snapshot.position.source_generation
        && !source_changes_match(
            workspace,
            &receipt.source_digests,
            snapshot.source_changes.as_deref(),
        )
    {
        Some("source change")
    } else if receipt.position.output_generation != snapshot.position.output_generation
        && !output_changes_are_our_own(
            workspace,
            &receipt.produced,
            snapshot.output_changes.as_deref(),
        )
    {
        Some("output change")
    } else {
        None
    }
}

fn changed_environment(expected: &BTreeMap<String, Option<String>>) -> Vec<String> {
    expected
        .iter()
        .filter(|(name, expected)| match std::env::var(name) {
            Ok(value) => expected.as_ref() != Some(&value),
            Err(std::env::VarError::NotPresent) => expected.is_some(),
            Err(std::env::VarError::NotUnicode(_)) => true,
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn changed_host_paths(workspace: &Path, receipt: &BuildReceipt) -> Vec<String> {
    let mut paths = path_fingerprint::changed(
        &receipt.host_paths,
        receipt.allow_not_a_directory,
        &workspace.join(".struo"),
    );
    paths.extend(
        receipt
            .host_answers
            .entries()
            .iter()
            .filter(|observation| {
                !is_command(observation) && !receipt_observation_holds(observation)
            })
            .map(|observation| match observation {
                Observation::ReadDir { path, .. } => path.clone(),
                Observation::Which { name, .. }
                | Observation::PathExecutable { name, .. }
                | Observation::EnvState { name, .. } => name.clone(),
                _ => "unknown host observation".to_owned(),
            }),
    );
    paths
}

/// Whether every reported output change is one this receipt's own build made.
///
/// A build does not wait for the platform to report the writes it just made:
/// after a compiler writes its output that report takes hundreds of
/// milliseconds to arrive, and waiting for it would put that on the end of
/// every build. The writes are reported to the next invocation instead, which
/// recognises them here by hashing what is on disk and comparing against what
/// the build recorded producing.
///
/// Anything else, including a path inside an output that the build did not
/// record, is a change by someone else and invalidates the receipt.
fn output_changes_are_our_own(
    workspace: &Path,
    produced: &BTreeMap<String, Digest>,
    changes: Option<&[String]>,
) -> bool {
    let Some(changes) = changes else {
        return false;
    };
    if changes.is_empty() {
        return true;
    }
    if produced.is_empty() {
        return false;
    }
    let mut affected = BTreeSet::new();
    for path in changes {
        // Check the outermost declared directory first, even for an exact child hit.
        let Some(output) = path
            .match_indices('/')
            .map(|(end, _)| &path[..end])
            .chain([path.as_str()])
            .find(|candidate| produced.contains_key(*candidate))
        else {
            return false;
        };
        affected.insert(output);
    }
    if affected
        .iter()
        .any(|output| workspace.join(output).symlink_metadata().is_err())
    {
        return false;
    }
    let recorded = crate::analysis::RecordedDigests::open(workspace);
    affected.into_iter().all(|output| {
        produced
            .get(output)
            .is_some_and(|expected| recorded.output_matches(workspace, output, *expected))
    })
}

fn source_changes_match(
    workspace: &Path,
    expected: &BTreeMap<String, Digest>,
    changes: Option<&[String]>,
) -> bool {
    let Some(changes) = changes else {
        return false;
    };
    changes.iter().all(|path| {
        expected.get(path).is_some_and(|expected| {
            struo_core::digest_source_path(workspace, path).is_ok_and(|actual| actual == *expected)
        })
    })
}

fn executable_fingerprint() -> Option<PathFingerprint> {
    if !cfg!(unix) {
        return None;
    }
    let executable = struo_host_tree::program::code().ok()?;
    path_fingerprint::fingerprint(&executable)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use struo_cas::ActionResult;
    use struo_core::EvidenceCacheState;
    use tempfile::TempDir;

    use super::*;

    const TEST_CONFIGURATION_PATH_SUFFIX: &str = "";

    async fn read(
        workspace: &Path,
        target: &str,
        sandbox: SandboxMode,
        suffix: &str,
    ) -> Option<BuildReceipt> {
        super::read(
            workspace,
            target,
            sandbox,
            suffix,
            &struo_frontend::analysis::analysis_resource_pool(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments, clippy::unused_async)]
    async fn store(
        workspace: &Path,
        target: &str,
        sandbox: SandboxMode,
        configuration_path_suffix: &str,
        configuration_digest: Digest,
        snapshot: &ChangeSnapshot,
        observations: Observations<'_>,
        record: &VerbRunRecord,
    ) {
        store_blocking(
            workspace,
            target,
            sandbox,
            configuration_path_suffix,
            configuration_digest,
            snapshot,
            observations,
            record,
        );
    }

    fn test_configuration_digest() -> Digest {
        Digest::of_bytes(b"test-configuration")
    }

    #[test]
    fn matching_child_does_not_hide_a_mismatched_output_directory() {
        let workspace = TempDir::new().unwrap();
        let root = workspace.path();
        std::fs::create_dir(root.join("tree")).unwrap();
        std::fs::write(root.join("tree/item"), b"current").unwrap();
        let digest = Digest::of_bytes(b"current");
        let recorded = crate::analysis::RecordedDigests::open(root);
        assert!(recorded.verify_output(root, "tree/item", digest));
        recorded.flush();

        let changes = ["tree/item".to_owned()];
        let mut produced = BTreeMap::from([("tree/item".to_owned(), digest)]);
        assert!(output_changes_are_our_own(root, &produced, Some(&changes)));
        produced.insert("tree".to_owned(), Digest::of_bytes(b"old tree"));
        assert!(!output_changes_are_our_own(root, &produced, Some(&changes)));
    }

    fn record() -> VerbRunRecord {
        VerbRunRecord {
            target: "app".to_string(),
            kind: "test".to_string(),
            verb: "build".to_string(),
            status: "completed".to_string(),
            action_digest: "abc".to_string(),
            cache: "miss".to_string(),
            output_groups: vec!["binary".to_string()],
            required_outputs: Vec::new(),
            outputs: vec![".struo/out/app/app".to_string()],
            test_results: None,
            dependency_inventory: None,
            input_digest: None,
            input_fingerprint: None,
            cache_state: EvidenceCacheState::Miss,
            result: ActionResult {
                exit_code: 0,
                stdout: None,
                stderr: None,
                outputs: BTreeMap::new(),
            },
        }
    }

    fn snapshot(source_generation: u64, output_generation: u64) -> ChangeSnapshot {
        ChangeSnapshot {
            position: ChangePosition {
                instance_id: "tracker".to_string(),
                source_generation,
                output_generation,
            },
            source_changes: Some(Vec::new()),
            output_changes: Some(Vec::new()),
        }
    }

    /// An intermediate output the build left in the cache is not missing from
    /// disk in any way that matters, so it must not cost every later
    /// invocation a full graph visit. A final output still has to be there.
    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn receipt_does_not_require_deferred_intermediate_outputs_on_disk() {
        let temporary = TempDir::new().unwrap();
        let output = temporary.path().join(".struo/out/app/app");
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let intermediate = ".struo/out/app/objects/main.o".to_string();
        let mut record = record();
        record.dependency_inventory = Some(struo_core::DependencyInventory {
            schema: 1,
            complete: true,
            coverage: BTreeMap::from([("ab".repeat(32), "fixture.v1".into())]),
            dependencies: vec![struo_core::ResolvedDependency {
                namespace: "fixture".into(),
                name: "library".into(),
                version: "1.2.3".into(),
                source_id: "cd".repeat(32),
                revision: String::new(),
                osv: None,
                declared_license: Some(struo_core::DeclaredLicense {
                    declaration: "MIT OR Apache-2.0".into(),
                    provenance: "manifest#license".into(),
                }),
            }],
            reservation: None,
        });
        record.outputs.push(intermediate.clone());
        let snapshot = snapshot(3, 5);
        let environment = BTreeMap::new();
        let no_host_paths = BTreeSet::new();
        let source_digests = BTreeMap::new();
        let stored = |deferred: BTreeSet<String>| {
            let record = record.clone();
            let snapshot = snapshot.clone();
            let environment = environment.clone();
            let no_host_paths = no_host_paths.clone();
            let source_digests = source_digests.clone();
            let workspace = temporary.path().to_path_buf();
            async move {
                store(
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                    test_configuration_digest(),
                    &snapshot,
                    Observations {
                        environment: &environment,
                        host_paths: &no_host_paths,
                        host_answers: Some(&ReceiptHostObservations::default()),
                        source_digests: &source_digests,
                        produced: &BTreeMap::new(),
                        deferred: &deferred,
                        selected: &BTreeMap::new(),
                        actions: Vec::new(),
                    },
                    &record,
                )
                .await;
                let receipt = read(
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                )
                .await;
                load(
                    &CacheProvider::open_local(workspace.join("cas")),
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                    Some(&snapshot),
                    receipt,
                )
                .await
            }
        };

        assert!(stored(BTreeSet::new()).await.is_none());
        let replayed = stored(BTreeSet::from([intermediate.clone()]))
            .await
            .unwrap();
        let inventory = replayed.dependency_inventory.as_ref().unwrap();
        assert!(inventory.complete);
        assert_eq!(inventory.dependencies[0].name, "library");
        assert_eq!(inventory.dependencies[0].version, "1.2.3");
        assert_eq!(
            inventory.dependencies[0]
                .declared_license
                .as_ref()
                .unwrap()
                .declaration,
            "MIT OR Apache-2.0"
        );
        let bus = struo_core::RunEventBus::new(8);
        let mut events = bus.subscribe();
        super::super::analysis::dependencies::report_record(&bus, &replayed).await;
        assert!(
            matches!(events.recv().await.unwrap(), struo_core::RunEvent::DependencyResolved { dependency, .. }
                if dependency.version == "1.2.3" && dependency.declared_license.as_ref().unwrap().declaration == "MIT OR Apache-2.0")
        );
        assert!(matches!(
            events.recv().await.unwrap(),
            struo_core::RunEvent::DependencyInventoryCompleted {
                complete: true,
                dependency_count: 1,
                ..
            }
        ));

        let path = receipt_path(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        );
        let mut large = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await
        .unwrap();
        let inventory = large.record.dependency_inventory.as_mut().unwrap();
        let package = inventory.dependencies[0].clone();
        inventory.dependencies = (0..2048)
            .map(|index| struo_core::ResolvedDependency {
                name: format!("library-{index}"),
                ..package.clone()
            })
            .collect();
        let bytes = serde_json::to_vec(&large).unwrap();
        tokio::fs::write(&path, &bytes).await.unwrap();
        let reservation = bytes.len() as u64 * 16 + 64 * 1024;
        let resources = std::sync::Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, reservation * 16 + 8192),
        ));
        let receipts = futures::future::join_all((0..32).map(|_| {
            super::read(
                temporary.path(),
                "app",
                SandboxMode::Off,
                TEST_CONFIGURATION_PATH_SUFFIX,
                &resources,
            )
        }))
        .await;
        let admitted = receipts.iter().filter(|receipt| receipt.is_some()).count();
        assert!(admitted > 0 && admitted < 32);
        drop(receipts);
        assert!(super::read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            &resources
        )
        .await
        .is_some());
        let smaller = std::sync::Arc::new(struo_core::ResourcePool::new(
            struo_core::ResourceLimits::new(1, reservation * 8),
        ));
        assert!(super::read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            &smaller
        )
        .await
        .is_none());

        tokio::fs::remove_file(&output).await.unwrap();
        assert!(stored(BTreeSet::from([intermediate])).await.is_none());
    }

    /// A cached command recorded under another inherited environment is asked
    /// again instead of invalidating the receipt, and only an answer that
    /// changed costs the build its fast path.
    #[cfg(unix)]
    #[tokio::test]
    async fn receipt_asks_cached_commands_again_under_another_environment() {
        use std::os::unix::fs::PermissionsExt as _;

        let temporary = TempDir::new().unwrap();
        let output = temporary.path().join(".struo/out/app/app");
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let tool = temporary.path().join("tool");
        std::fs::write(&tool, "#!/bin/sh\nprintf x >> count\nprintf answer\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tool = tool.to_str().unwrap().to_owned();
        let snapshot = snapshot(3, 5);
        let loaded = |answer: &'static str, known_environment: bool| {
            let mut host_answers = ReceiptHostObservations::default();
            host_answers
                .answers
                .push_for_test(Observation::CachedCommand {
                    argv: vec![tool.clone()],
                    program: tool.clone(),
                    inputs: Vec::new(),
                    env: BTreeMap::new(),
                    files: BTreeMap::new(),
                    cwd: temporary.path().to_str().unwrap().to_owned(),
                    merge_stderr: false,
                    check: true,
                    identity: None,
                    output_sha256: hex::encode(<sha2::Sha256 as sha2::Digest>::digest(answer)),
                    environment_sha256: "recorded elsewhere".to_owned(),
                });
            let workspace = temporary.path().to_path_buf();
            let snapshot = snapshot.clone();
            async move {
                store(
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                    test_configuration_digest(),
                    &snapshot,
                    Observations {
                        environment: &BTreeMap::new(),
                        host_paths: &BTreeSet::new(),
                        host_answers: Some(&host_answers),
                        source_digests: &BTreeMap::new(),
                        produced: &BTreeMap::new(),
                        deferred: &BTreeSet::new(),
                        selected: &BTreeMap::new(),
                        actions: Vec::new(),
                    },
                    &record(),
                )
                .await;
                let mut hits = Vec::new();
                for attempt in 0..2 {
                    let mut receipt = read(
                        &workspace,
                        "app",
                        SandboxMode::Off,
                        TEST_CONFIGURATION_PATH_SUFFIX,
                    )
                    .await
                    .unwrap();
                    assert_eq!(
                        receipt.command_environments.len(),
                        1 + usize::from(!known_environment) * attempt
                    );
                    if !known_environment && attempt == 0 {
                        receipt.command_environments = vec!["another environment".to_owned()];
                    }
                    hits.push(
                        load(
                            &CacheProvider::open_local(workspace.join("cas")),
                            &workspace,
                            "app",
                            SandboxMode::Off,
                            TEST_CONFIGURATION_PATH_SUFFIX,
                            Some(&snapshot),
                            Some(receipt),
                        )
                        .await
                        .is_some(),
                    );
                    if hits == [false] {
                        break;
                    }
                }
                hits
            }
        };
        let runs = || std::fs::read_to_string(temporary.path().join("count")).unwrap_or_default();

        assert_eq!(loaded("not asked", true).await, [true, true]);
        assert_eq!(runs(), "");
        // Asked once, then remembered beside the environment it replaced.
        assert_eq!(loaded("answer", false).await, [true, true]);
        assert_eq!(runs(), "x");
        assert_eq!(loaded("another answer", false).await, [false]);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn receipt_requires_the_same_tracker_snapshot_and_outputs() {
        let temporary = TempDir::new().unwrap();
        let output = temporary.path().join(".struo/out/app/app");
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let snapshot = snapshot(3, 5);
        let environment = BTreeMap::new();
        let no_host_paths = BTreeSet::new();
        let source_digests = BTreeMap::new();
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &snapshot,
            Observations {
                environment: &environment,
                host_paths: &no_host_paths,
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &BTreeMap::new(),
                actions: Vec::new(),
            },
            &record(),
        )
        .await;

        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        let mut legacy = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await
        .unwrap();
        legacy.schema = "struo.build-receipt.v5".to_owned();
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            Some(legacy)
        )
        .await
        .is_none());
        let loaded = load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            receipt,
        )
        .await
        .unwrap();
        assert_eq!(loaded.cache, "hit");

        let mut changed_environment = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await
        .unwrap();
        changed_environment.inherited_environment_sha256 = Some("previous environment".to_owned());
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            Some(changed_environment),
        )
        .await
        .is_none());

        let changed = ChangeSnapshot {
            position: ChangePosition {
                source_generation: 4,
                ..snapshot.position.clone()
            },
            source_changes: None,
            ..snapshot.clone()
        };
        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&changed),
            receipt,
        )
        .await
        .is_none());

        let host_tool = temporary.path().join("tool");
        tokio::fs::write(&host_tool, b"one").await.unwrap();
        tokio::time::sleep(struo_host_tree::SETTLE_WINDOW * 2).await;
        let host_paths = BTreeSet::from([host_tool.clone().into_os_string()]);
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &snapshot,
            Observations {
                environment: &environment,
                host_paths: &host_paths,
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &BTreeMap::new(),
                actions: Vec::new(),
            },
            &record(),
        )
        .await;
        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            receipt,
        )
        .await
        .is_some());

        tokio::fs::write(host_tool, b"two").await.unwrap();
        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            receipt,
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn receipt_without_declared_outputs_requires_validation() {
        let temporary = TempDir::new().unwrap();
        let snapshot = snapshot(3, 5);
        let environment = BTreeMap::new();
        let no_host_paths = BTreeSet::new();
        let source_digests = BTreeMap::new();
        let mut empty_output_record = record();
        empty_output_record.outputs.clear();
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &snapshot,
            Observations {
                environment: &environment,
                host_paths: &no_host_paths,
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &BTreeMap::new(),
                actions: Vec::new(),
            },
            &empty_output_record,
        )
        .await;

        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&snapshot),
            receipt,
        )
        .await
        .is_none());
    }

    /// A target without actions of its own, such as a workspace aggregate,
    /// reuses its receipt while the dependency outputs it restored are on
    /// disk as restored, and validates again once one is modified or gone,
    /// even though the tracker reports no change.
    #[tokio::test]
    async fn receipt_of_an_aggregate_requires_its_selected_dependency_outputs() {
        let temporary = TempDir::new().unwrap();
        let snapshot = snapshot(3, 5);
        let environment = BTreeMap::new();
        let no_host_paths = BTreeSet::new();
        let source_digests = BTreeMap::new();
        let relative = ".struo/out/lib/liblib.rlib";
        let output = temporary.path().join(relative);
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, b"rlib").unwrap();
        let selected = struo_core::capture_outputs_admitted(
            &[struo_core::WorkspacePath::try_from(relative).unwrap()],
            temporary.path(),
            &CacheProvider::open_local(temporary.path().join("cas")),
            struo_core::OutputSymlinkMode::default(),
            None,
        )
        .await
        .unwrap();
        let mut aggregate = record();
        aggregate.outputs.clear();
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &snapshot,
            Observations {
                environment: &environment,
                host_paths: &no_host_paths,
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &selected,
                actions: Vec::new(),
            },
            &aggregate,
        )
        .await;
        let cache = CacheProvider::open_local(temporary.path().join("cas"));
        let load_receipt = || async {
            let receipt = read(
                temporary.path(),
                "app",
                SandboxMode::Off,
                TEST_CONFIGURATION_PATH_SUFFIX,
            )
            .await;
            load(
                &cache,
                temporary.path(),
                "app",
                SandboxMode::Off,
                TEST_CONFIGURATION_PATH_SUFFIX,
                Some(&snapshot),
                receipt,
            )
            .await
        };
        assert!(load_receipt().await.is_some());
        std::fs::write(&output, b"edit").unwrap();
        assert!(load_receipt().await.is_none());
        std::fs::write(&output, b"rlib").unwrap();
        assert!(load_receipt().await.is_some());
        std::fs::remove_file(&output).unwrap();
        assert!(load_receipt().await.is_none());
    }

    /// A hit counts the build's actions as used so the cache keeps them,
    /// even when the watcher moved since the receipt was written, and at most
    /// once per interval across invocations.
    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn a_receipt_hit_counts_its_actions_as_used_once_per_interval() {
        let temporary = TempDir::new().unwrap();
        let source = temporary.path().join("src/main.rs");
        let output = temporary.path().join(".struo/out/app/app");
        tokio::fs::create_dir_all(source.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&source, b"source").await.unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let cache = CacheProvider::open_local(temporary.path().join("cas"));
        let action = Digest::of_bytes(b"compile");
        cache
            .put_action_result(&action, &record().result)
            .await
            .unwrap();
        let action_file = temporary
            .path()
            .join("cas/actions")
            .join(&action.to_hex()[..2])
            .join(format!("{}.json", &action.to_hex()[2..]));
        let long_ago = SystemTime::now() - Duration::from_hours(72);
        let age = || {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&action_file)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        };
        let last_used = || std::fs::metadata(&action_file).unwrap().modified().unwrap();
        let initial = snapshot(3, 5);
        let source_digests = BTreeMap::from([(
            "src/main.rs".to_string(),
            struo_core::digest_source_path(temporary.path(), "src/main.rs").unwrap(),
        )]);
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &initial,
            Observations {
                environment: &BTreeMap::new(),
                host_paths: &BTreeSet::new(),
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &BTreeMap::new(),
                actions: vec![action],
            },
            &record(),
        )
        .await;
        let moved = |generation| ChangeSnapshot {
            position: ChangePosition {
                source_generation: generation,
                ..initial.position.clone()
            },
            source_changes: Some(vec!["src/main.rs".to_string()]),
            ..initial.clone()
        };
        let hit = |snapshot: ChangeSnapshot, marked_minutes_ago: Option<u64>| {
            let cache = cache.clone();
            let workspace = temporary.path().to_path_buf();
            async move {
                let mut receipt = read(
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                )
                .await
                .unwrap();
                if let Some(minutes) = marked_minutes_ago {
                    receipt.actions_marked_unix_ms =
                        unix_ms(SystemTime::now() - Duration::from_mins(minutes));
                }
                load(
                    &cache,
                    &workspace,
                    "app",
                    SandboxMode::Off,
                    TEST_CONFIGURATION_PATH_SUFFIX,
                    Some(&snapshot),
                    Some(receipt),
                )
                .await
                .is_some()
            }
        };

        age();
        assert!(hit(moved(4), Some(20)).await);
        assert!(
            last_used() > long_ago + Duration::from_hours(71),
            "a hit after an edit still counts the action as used"
        );

        age();
        assert!(hit(moved(4), None).await);
        assert_eq!(
            last_used(),
            long_ago,
            "the previous hit recorded its mark in the receipt, which throttles this one"
        );
    }

    #[tokio::test]
    async fn receipt_reconciles_an_identical_observed_source_rewrite() {
        let temporary = TempDir::new().unwrap();
        let source = temporary.path().join("src/main.rs");
        let output = temporary.path().join(".struo/out/app/app");
        tokio::fs::create_dir_all(source.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::create_dir_all(output.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&source, b"source").await.unwrap();
        tokio::fs::write(&output, b"binary").await.unwrap();
        let initial = snapshot(3, 5);
        let environment = BTreeMap::new();
        let host_paths = BTreeSet::new();
        let source_digests = BTreeMap::from([(
            "src/main.rs".to_string(),
            struo_core::digest_source_path(temporary.path(), "src/main.rs").unwrap(),
        )]);
        store(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            test_configuration_digest(),
            &initial,
            Observations {
                environment: &environment,
                host_paths: &host_paths,
                host_answers: Some(&ReceiptHostObservations::default()),
                source_digests: &source_digests,
                produced: &BTreeMap::new(),
                deferred: &BTreeSet::new(),
                selected: &BTreeMap::new(),
                actions: Vec::new(),
            },
            &record(),
        )
        .await;

        let changed = ChangeSnapshot {
            position: ChangePosition {
                source_generation: 4,
                ..initial.position.clone()
            },
            source_changes: Some(vec!["src/main.rs".to_string()]),
            ..initial.clone()
        };
        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&changed),
            receipt,
        )
        .await
        .is_some());

        tokio::fs::write(source, b"changed").await.unwrap();
        let changed_again = ChangeSnapshot {
            position: ChangePosition {
                source_generation: 5,
                ..initial.position
            },
            source_changes: Some(vec!["src/main.rs".to_string()]),
            ..changed
        };
        let receipt = read(
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
        )
        .await;
        assert!(load(
            &CacheProvider::open_local(temporary.path().join("cas")),
            temporary.path(),
            "app",
            SandboxMode::Off,
            TEST_CONFIGURATION_PATH_SUFFIX,
            Some(&changed_again),
            receipt,
        )
        .await
        .is_none());
    }
}
