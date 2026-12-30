use std::collections::{BTreeMap, BTreeSet};

mod content_keys;
mod fingerprint_inputs;
mod host_observations;

use struo_cas::{ActionResult, Digest};
use struo_core::{EvidenceCacheState, SandboxMode};
use struo_frontend::analysis::{AnalysisObservations, Observation, TransitiveSets};
use struo_frontend::Target;
use tempfile::TempDir;

use super::super::source_digest_cache::KnownChanges;
use super::super::BuildOutcome;
use super::TargetOutcomes;
use struo_session::commands::change_tracker::ChangePosition;

fn target(package: &str, name: &str) -> struo_frontend::GraphTarget {
    let target = Target {
        package: package.to_string(),
        kind: "script".to_string(),
        name: name.to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };
    struo_frontend::graph_from_targets(&[target]).remove(0)
}

fn outcome(outputs: &[&str]) -> BuildOutcome {
    BuildOutcome {
        workspace_local: false,
        provider: serde_json::json!({"ok": true}).into(),
        action_digest: Digest::of_bytes(b"action"),
        input_digest: None,
        input_fingerprint: None,
        source_digests: None,
        available_inputs: BTreeMap::new(),
        outputs: outputs.iter().map(|o| (*o).to_string()).collect(),
        cache_tag: "hit",
        cache_state: EvidenceCacheState::Hit,
        result: ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::new(),
        },
        cached_results: Vec::new(),
        intermediate_outputs: std::collections::BTreeSet::new(),
        read_only_outputs: std::collections::BTreeSet::new(),
        per_action_outcomes: Vec::new(),
        tracked_reads: None,
        cache_keys: Vec::new(),
        input_layer: None,
    }
}

fn observations(package: &str, patterns: &[&str]) -> AnalysisObservations {
    expansion_observations("glob", package, patterns)
}

fn expansion_observations(
    expansion: &str,
    package: &str,
    patterns: &[&str],
) -> AnalysisObservations {
    let mut recorded = AnalysisObservations::default();
    recorded.push_for_test(Observation::Paths {
        expansion: expansion.to_string(),
        package: package.to_string(),
        patterns: patterns.iter().map(|p| (*p).to_string()).collect(),
        excludes: Vec::new(),
        matches: Vec::new(),
    });
    recorded
}

fn inputs(paths: &[&str]) -> struo_frontend::analysis::DeclaredInputs {
    paths.iter().map(|p| (*p).to_string()).collect()
}

fn changed(sources: &[&str], outputs: &[&str]) -> KnownChanges {
    KnownChanges::Since {
        position: None,
        sources: Some(sources.iter().map(|p| (*p).to_string()).collect()),
        outputs: Some(outputs.iter().map(|p| (*p).to_string()).collect()),
    }
}

fn position() -> ChangePosition {
    ChangePosition {
        instance_id: "tracker".to_string(),
        source_generation: 1,
        output_generation: 1,
    }
}

/// Rewrite the record stored for `target_id` in place.
fn edit_record(outcomes: &TargetOutcomes, target_id: &str, edit: impl FnOnce(&mut super::Record)) {
    let path = outcomes.record_path(&outcomes.stored[target_id]);
    let mut record = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    edit(&mut record);
    std::fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
}

/// Records survive to the next invocation, which is the whole point.
fn round_trip(workspace: &TempDir, write: impl FnOnce(&TargetOutcomes)) -> TargetOutcomes {
    let mut outcomes = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        None,
        TransitiveSets::default(),
    );
    // These tests supply synthetic tracker positions, independently of host policy.
    outcomes.persisted = true;
    write(&outcomes);
    outcomes.save(Some(&position()));
    TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        TransitiveSets::default(),
    )
}

#[test]
fn a_target_nothing_touched_is_reused() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&["apps/tool/src/lib.rs"]),
            &outcome(&[".struo/out/tool/tool"]),
        );
    });

    let reused = reopened.reuse(&target, "key", &changed(&["apps/other/src/lib.rs"], &[]));

    assert!(reused.is_some());
    for changes in [
        KnownChanges::Since {
            position: None,
            sources: Some(BTreeSet::new()),
            outputs: None,
        },
        KnownChanges::Since {
            position: None,
            sources: None,
            outputs: Some(BTreeSet::new()),
        },
    ] {
        assert!(reopened.reuse(&target, "key", &changes).is_none());
    }
}

/// The watcher does not follow links, so it cannot say that the file a linked
/// input resolves to, possibly outside the workspace, is unchanged.
#[cfg(unix)]
#[test]
fn a_target_reading_a_linked_file_is_checked_again_instead_of_on_the_watchers_word() {
    let workspace = TempDir::new().unwrap();
    let elsewhere = TempDir::new().unwrap();
    std::fs::write(elsewhere.path().join("Demo.txt"), "red").unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "one").unwrap();
    std::os::unix::fs::symlink(
        elsewhere.path().join("Demo.txt"),
        workspace.path().join("Demo.txt"),
    )
    .unwrap();
    let cache = super::super::SourceDigestCache::open(workspace.path());
    let lost = super::super::SourceDigestCache::open(workspace.path());
    let linked = target("", "linked");
    let plain = target("", "plain");
    let reopened = round_trip(&workspace, |outcomes| {
        for (target, input) in [(&linked, "Demo.txt"), (&plain, "lib.rs")] {
            let mut built = outcome(&[]);
            built.source_digests = Some(BTreeMap::from([(
                input.to_string(),
                cache.digest(workspace.path(), input).unwrap(),
            )]));
            outcomes.record(
                target,
                "key".to_string(),
                &AnalysisObservations::default(),
                &inputs(&[input]),
                &built,
            );
        }
    });
    let nothing = changed(&[], &[]);
    assert!(reopened
        .reusable(&linked, "key", &nothing, Some(&cache), false)
        .is_some());

    std::fs::write(elsewhere.path().join("Demo.txt"), "blue").unwrap();
    std::fs::write(workspace.path().join("lib.rs"), "two").unwrap();

    assert!(reopened
        .reusable(&linked, "key", &nothing, Some(&cache), false)
        .is_none());
    assert!(
        reopened
            .reusable(&plain, "key", &nothing, Some(&lost), false)
            .is_none(),
        "a source the cache has no entry for is checked too"
    );
    assert!(
        reopened
            .reusable(&plain, "key", &nothing, Some(&cache), false)
            .is_some(),
        "the watcher still vouches for a plain file it knows"
    );
}

/// Reusing an outcome must count every action behind it as used, including
/// Struo's own file plumbing that the reported per-action outcomes omit, or
/// cache collection evicts the outputs a later reuse needs.
#[test]
fn a_reused_outcome_carries_every_cache_key_and_marks_use_once_per_interval() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let compile = Digest::of_bytes(b"compile");
    let write_file = Digest::of_bytes(b"write-file");
    let mut built = outcome(&[]);
    built.cache_keys = vec![compile, write_file];
    let first = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        None,
        TransitiveSets::default(),
    );
    assert!(first.marks_use(), "a first invocation counts reuse as use");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &built,
        );
    });
    assert!(
        !reopened.marks_use(),
        "invocations within the interval do not mark again"
    );

    let reused = reopened
        .reuse(&target, "key", &changed(&[], &[]))
        .expect("nothing changed");
    assert_eq!(reused.cache_keys, vec![compile, write_file]);
    reopened.note_used(&reused);
    let used = reopened.used_actions();
    assert_eq!(used.len(), 2);
    assert!(used.contains(&compile) && used.contains(&write_file));
}

#[test]
fn editing_a_file_the_target_declared_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&["apps/tool/src/lib.rs"]),
            &outcome(&[".struo/out/tool/tool"]),
        );
    });

    assert!(reopened
        .reuse(&target, "key", &changed(&["apps/tool/src/lib.rs"], &[]))
        .is_none());
}

/// A file that did not exist when the record was written is in no list of
/// declared inputs, and yet an expansion the target ran would have selected it.
#[test]
fn a_file_appearing_under_an_expanded_pattern_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&["apps/tool/src/lib.rs"]),
            &outcome(&[".struo/out/tool/tool"]),
        );
    });

    assert!(reopened
        .reuse(&target, "key", &changed(&["apps/tool/src/added.rs"], &[]))
        .is_none());
}

#[test]
fn a_changed_output_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&[]),
            &outcome(&[".struo/out/tool"]),
        );
    });

    assert!(reopened
        .reuse(&target, "key", &changed(&[], &[".struo/out/tool/tool"]))
        .is_none());
}

#[test]
fn a_missing_recorded_action_output_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let mut built = outcome(&[".struo/out/tool/tool"]);
    built.result.outputs.insert(
        ".struo/out/tool/tool".to_string(),
        Digest::of_bytes(b"tool output"),
    );
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&[]),
            &built,
        );
    });

    assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
}

/// The watcher only watches outputs of targets someone requested, so a
/// dependency's output can be modified without being reported.
#[tokio::test]
async fn an_unreported_change_to_an_output_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let relative = ".struo/out/tool/tool";
    let output = workspace.path().join(relative);
    std::fs::create_dir_all(output.parent().unwrap()).unwrap();
    std::fs::write(&output, "built").unwrap();
    let mut built = outcome(&[relative]);
    built.result.outputs = struo_core::capture_outputs_admitted(
        &[struo_core::WorkspacePath::try_from(relative).unwrap()],
        workspace.path(),
        &struo_cas::CacheProvider::open_local(workspace.path().join("cache")),
        struo_core::OutputSymlinkMode::default(),
        None,
    )
    .await
    .unwrap();
    let digests = super::super::SourceDigestCache::open(workspace.path());
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&[]),
            &built,
        );
    });
    let nothing = changed(&[], &[]);
    assert!(reopened
        .reusable(&target, "key", &nothing, Some(&digests), false)
        .is_some());

    std::fs::write(&output, "other").unwrap();

    assert!(reopened
        .reusable(&target, "key", &nothing, Some(&digests), false)
        .is_none());
}

#[tokio::test]
async fn dependency_snapshot_requires_the_same_graph_and_unchanged_dependencies() {
    use crate::analysis::{BuildSession, DependencyInputs, InputLayers};
    use std::sync::Arc;

    let workspace = TempDir::new().unwrap();
    let cache = struo_cas::CacheProvider::open_local(workspace.path().join("cache"));
    let dep = target("", "dep");
    let mut root = target("", "app");
    root.deps.push(dep.label.id.clone());
    let mut session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        vec![dep.clone(), root.clone()],
        struo_frontend::analysis::AnalysisEngine::from_source("").unwrap(),
        SandboxMode::Off,
    );
    let graph = Digest::of_bytes(b"settled");
    let targets = session.graph_targets();
    let reachable = targets.keys().cloned().collect();
    let mut built = outcome(&[]);
    built.cache_keys.push(Digest::of_bytes(b"compile"));
    let saved = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &dep,
            "key".into(),
            &AnalysisObservations::default(),
            &inputs(&["dep.rs"]),
            &built,
        );
    });
    let source = workspace.path().join("dep.rs");
    std::fs::write(&source, "original").unwrap();
    session
        .source_digest_cache
        .digest(workspace.path(), "dep.rs")
        .unwrap();
    saved.carry_forward(&dep.label.id);
    let original = DependencyInputs {
        providers: vec![built.provider.clone()],
        providers_by_role: BTreeMap::new(),
        action_digests: vec![(dep.label.id.clone(), built.action_digest)],
        definition_action_digests: None,
        input_layers: InputLayers::default(),
        early_dependencies: false,
    };
    saved
        .snapshot_dependencies(
            &session.build_context(),
            graph,
            &root,
            &reachable,
            &original,
        )
        .unwrap();
    session.target_outcomes = Arc::new(TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        TransitiveSets::default(),
    ));
    let store = Arc::clone(&session.target_outcomes);
    for (key, changes) in [
        (graph, KnownChanges::Unknown),
        (Digest::of_bytes(b"other graph"), changed(&["app.rs"], &[])),
        (graph, changed(&["dep.rs"], &[])),
    ] {
        session.with_known_changes(changes);
        assert!(store
            .restore_dependencies(
                &session.build_context(),
                key,
                &root.label.id,
                &targets,
                &reachable
            )
            .await
            .is_none());
        assert!(store.used_actions().is_empty());
    }
    session.with_known_changes(changed(&["app.rs"], &[]));
    let restored = store
        .restore_dependencies(
            &session.build_context(),
            graph,
            &root.label.id,
            &targets,
            &reachable,
        )
        .await
        .unwrap();
    assert_eq!(restored.providers, original.providers);
    assert_eq!(restored.action_digests, original.action_digests);
    assert_eq!(store.used_actions(), built.cache_keys);
}

#[test]
fn a_missing_intermediate_output_does_not_visit_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/image", "image");
    let mut built = outcome(&[]);
    built.result.outputs.insert(
        ".struo/out/image/instructions/2/image".to_string(),
        Digest::of_bytes(b"snapshot"),
    );
    built
        .intermediate_outputs
        .insert(".struo/out/image/instructions/2/image".to_string());
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/image", &["Dockerfile"]),
            &inputs(&[]),
            &built,
        );
    });

    let reused = reopened.reuse(&target, "key", &changed(&[], &[])).unwrap();
    assert!(reused
        .intermediate_outputs
        .contains(".struo/out/image/instructions/2/image"));
}

/// The name folds in the target definition and its dependencies' outcomes, so a
/// dependency that rebuilt gives everything above it a different name.
#[test]
fn a_different_name_is_a_different_build() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&[]),
            &outcome(&[".struo/out/tool/tool"]),
        );
    });

    assert!(reopened
        .reuse(&target, "a-dependency-rebuilt", &changed(&[], &[]))
        .is_none());
}

/// An outcome that declined to be cached has to run every time, so it is never
/// recorded.
#[test]
fn an_uncacheable_outcome_is_never_recorded() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let mut bypass = outcome(&[".struo/out/tool/tool"]);
    bypass.cache_state = EvidenceCacheState::Bypass;
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &bypass,
        );
    });

    assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
}

#[test]
fn mandatory_uncached_actions_cannot_be_recorded_or_replayed_as_hits() {
    let target = target("apps/tool", "tool");
    let mut built = outcome(&[]);
    built.per_action_outcomes = vec![super::super::PerActionOutcome {
        action_digest: Digest::of_bytes(b"check"),
        identifier: Some("check".into()),
        display_name: None,
        source_files: Vec::new(),
        presentation: None,
        history: None,
        index: 0,
        cache_state: EvidenceCacheState::Hit,
        duration_ms: 0,
        exit_code: 0,
    }];
    for aggregate_bypass in [false, true] {
        let workspace = TempDir::new().unwrap();
        let reopened = round_trip(&workspace, |outcomes| {
            outcomes.record(
                &target,
                "key".to_string(),
                &AnalysisObservations::default(),
                &inputs(&[]),
                &built,
            );
        });
        edit_record(&reopened, &target.label.id, |record| {
            if aggregate_bypass {
                record.cache_state = EvidenceCacheState::Bypass;
            } else {
                record.per_action_outcomes[0].cache_state = EvidenceCacheState::Bypass;
            }
        });
        assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
    }

    let workspace = TempDir::new().unwrap();
    built.per_action_outcomes[0].cache_state = EvidenceCacheState::Bypass;
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &built,
        );
    });
    assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
}

/// Each target's record stands alone: losing one costs only that target a
/// visit, and a target the next build no longer reaches takes its record file
/// with it, so the directory stays the size of the graph.
#[test]
fn each_target_keeps_its_own_record() {
    let workspace = TempDir::new().unwrap();
    let kept = target("apps/kept", "kept");
    let lost = target("apps/lost", "lost");
    let reopened = round_trip(&workspace, |outcomes| {
        for (target, output) in [(&kept, ".struo/out/kept"), (&lost, ".struo/out/lost")] {
            outcomes.record(
                target,
                "key".to_string(),
                &AnalysisObservations::default(),
                &inputs(&[]),
                &outcome(&[output]),
            );
        }
    });
    let lost_record = reopened.record_path(&reopened.stored[&lost.label.id]);
    std::fs::write(&lost_record, b"{").unwrap();
    let reopened = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        TransitiveSets::default(),
    );

    assert!(reopened.reuse(&kept, "key", &changed(&[], &[])).is_some());
    assert!(reopened.reuse(&lost, "key", &changed(&[], &[])).is_none());

    reopened.carry_forward(&kept.label.id);
    reopened.save(Some(&position()));
    let records = std::fs::read_dir(lost_record.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(
        records,
        [reopened.record_path(&reopened.stored[&kept.label.id])]
    );
}

/// With no watcher there is nothing to say what moved, so nothing is reused.
/// Records describe one moment. When the caller's account of the window is
/// relative to a different one, nothing can be said about what moved since,
/// so the records are not used.
#[test]
fn records_from_another_moment_are_not_used() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let mut outcomes = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        None,
        TransitiveSets::default(),
    );
    outcomes.persisted = true;
    outcomes.record(
        &target,
        "key".to_string(),
        &AnalysisObservations::default(),
        &inputs(&[]),
        &outcome(&[".struo/out/tool/tool"]),
    );
    outcomes.save(Some(&position()));

    let elsewhere = ChangePosition {
        source_generation: 99,
        ..position()
    };
    let reopened = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&elsewhere),
        TransitiveSets::default(),
    );

    assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
}

#[test]
fn an_unknown_window_reuses_nothing() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &outcome(&[".struo/out/tool/tool"]),
        );
    });

    assert!(reopened
        .reuse(&target, "key", &KnownChanges::Unknown)
        .is_none());
}

/// A walk owns everything under its directory, so a file dropped in there is a
/// target that has to be visited again. Matching the directory as a glob
/// pattern instead would quietly reuse the outcome.
#[test]
fn a_file_appearing_under_a_walked_directory_visits_it_again() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/Hello", "Hello");
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &expansion_observations("walk_workspace_files", "", &["apps/Hello/Sources"]),
            &inputs(&[]),
            &outcome(&[".struo/out/Hello/Hello"]),
        );
    });

    assert!(reopened
        .reuse(
            &target,
            "key",
            &changed(&["apps/Hello/Sources/Extra.h"], &[])
        )
        .is_none());
}

/// Reusing a record means this invocation did no work, so it reports a hit even
/// when the build that produced the record had to compile.
#[test]
fn a_reused_outcome_reports_a_hit_however_it_was_produced() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let mut compiled = outcome(&[".struo/out/tool/tool"]);
    compiled.cache_state = EvidenceCacheState::Miss;
    compiled.cache_tag = "miss";
    compiled.per_action_outcomes = (0..2)
        .map(|index| super::super::PerActionOutcome {
            action_digest: Digest::of_bytes(format!("action-{index}").as_bytes()),
            identifier: Some(format!("action-{index}")),
            display_name: Some(format!("Compile source-{index}.c")),
            source_files: vec![format!("src/source-{index}.c")],
            history: Some(struo_core::ActionHistoryKey {
                namespace: "test.history.v1".into(),
                key: format!("compile-{index}"),
            }),
            presentation: Some(struo_core::ActionPresentation {
                context: vec![struo_core::ActionContext {
                    key: "custom.mode".into(),
                    value: "test".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            index,
            cache_state: EvidenceCacheState::Miss,
            duration_ms: 42,
            exit_code: 0,
        })
        .collect();
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &compiled,
        );
    });

    let reused = reopened
        .reuse(&target, "key", &changed(&[], &[]))
        .expect("nothing moved, so the record still describes this build");

    assert_eq!(reused.cache_state, EvidenceCacheState::Hit);
    assert_eq!(reused.cache_tag, "hit");
    assert_eq!(reused.per_action_outcomes.len(), 2);
    for (index, action) in reused.per_action_outcomes.iter().enumerate() {
        assert_eq!(
            action.identifier.as_deref(),
            Some(format!("action-{index}").as_str())
        );
        assert_eq!(
            action.display_name.as_deref(),
            Some(format!("Compile source-{index}.c").as_str())
        );
        assert_eq!(action.source_files, [format!("src/source-{index}.c")]);
        assert_eq!(
            action.history.as_ref().unwrap().key,
            format!("compile-{index}")
        );
        assert_eq!(
            action.presentation.as_ref().unwrap().context[0].value,
            "test"
        );
        assert_eq!(action.index as usize, index);
        assert_eq!(
            action.action_digest,
            Digest::of_bytes(format!("action-{index}").as_bytes())
        );
        assert_eq!(action.cache_state, EvidenceCacheState::Hit);
        assert_eq!(action.duration_ms, 0);
    }
}

/// The build that wrote a record put its outputs on disk, but by the next
/// invocation any of them may be gone, so a dependent must restore what it
/// reads rather than trust that they are still there.
#[test]
fn a_reused_outcome_does_not_claim_its_outputs_are_on_disk() {
    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let output = ".struo/out/tool/tool";
    std::fs::create_dir_all(workspace.path().join(".struo/out/tool")).unwrap();
    std::fs::write(workspace.path().join(output), b"tool").unwrap();
    let mut produced = outcome(&[output]);
    produced.available_inputs.insert(
        output.to_string(),
        super::super::AvailableInput {
            blob_digest: Digest::of_bytes(b"tool"),
            same_target: true,
            materialized: true,
        },
    );
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &observations("apps/tool", &["src/*.rs"]),
            &inputs(&["apps/tool/src/lib.rs"]),
            &produced,
        );
    });

    let reused = reopened
        .reuse(&target, "key", &changed(&[], &[]))
        .expect("an untouched target is reused");

    let input = reused.available_inputs[output];
    assert!(!input.materialized);
    assert_eq!(input.blob_digest, Digest::of_bytes(b"tool"));
}

#[test]
fn fingerprint_references_round_trip_and_missing_nodes_prevent_reuse() {
    use struo_core::{InputFingerprintComponent, InputFingerprintManifest};

    let workspace = TempDir::new().unwrap();
    let target = target("apps/tool", "tool");
    let digest = Digest::of_bytes(b"input");
    let fingerprint = InputFingerprintManifest::new(
        digest,
        vec![InputFingerprintComponent::new(
            "source",
            "src/history.rs",
            digest,
        )],
    );
    let mut built = outcome(&[]);
    built.input_digest = Some(digest);
    built.input_fingerprint = Some(fingerprint.clone());
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record(
            &target,
            "key".to_string(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &built,
        );
    });
    let raw = std::fs::read(reopened.record_path(&reopened.stored[&target.label.id])).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("src/history.rs"));
    let reused = reopened.reuse(&target, "key", &changed(&[], &[])).unwrap();
    assert_eq!(reused.input_fingerprint, Some(fingerprint));
    drop(reopened);
    std::fs::remove_dir_all(workspace.path().join(".struo/fingerprints")).unwrap();
    let reopened = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        TransitiveSets::default(),
    );
    assert!(reopened.reuse(&target, "key", &changed(&[], &[])).is_none());
}
