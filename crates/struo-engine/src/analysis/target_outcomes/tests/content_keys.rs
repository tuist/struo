use super::*;
use crate::analysis::actions::{legacy_outputs::FingerprintKind, Producers};
use crate::analysis::input_layers::InputLayers;
use crate::analysis::target_outcomes::{key_borrowed, key_borrowed_split};
use crate::analysis::AvailableInput;

fn available(bytes: &[u8]) -> AvailableInput {
    AvailableInput {
        blob_digest: Digest::of_bytes(bytes),
        same_target: false,
        materialized: true,
    }
}

#[test]
fn local_outcome_key_tracks_contents_even_when_producer_actions_are_unchanged() {
    let actions = vec![("producer".to_string(), Digest::of_bytes(b"same action"))];
    let mut inputs = BTreeMap::from([("gen".to_string(), available(b"before"))]);
    let before = super::super::key("analysis", &actions, &inputs);
    inputs.get_mut("gen").unwrap().materialized = false;
    inputs.get_mut("gen").unwrap().same_target = true;
    assert_eq!(before, super::super::key("analysis", &actions, &inputs));
    inputs.get_mut("gen").unwrap().blob_digest = Digest::of_bytes(b"after");
    assert_ne!(before, super::super::key("analysis", &actions, &inputs));
    let renamed = BTreeMap::from([("other".to_string(), available(b"before"))]);
    assert_ne!(before, super::super::key("analysis", &actions, &renamed));
}

#[test]
fn local_outcome_key_canonicalizes_dependency_order_and_component_boundaries() {
    let actions = [
        ("one".to_string(), Digest::of_bytes(b"one")),
        ("two".to_string(), Digest::of_bytes(b"two")),
    ];
    assert_eq!(
        super::super::key("analysis", &actions, &BTreeMap::new()),
        super::super::key(
            "analysis",
            &[actions[1].clone(), actions[0].clone()],
            &BTreeMap::new()
        )
    );
    let inputs = BTreeMap::from([
        ("one".to_string(), available(b"one")),
        ("two".to_string(), available(b"two")),
    ]);
    assert_ne!(
        super::super::key("analysis", &actions, &BTreeMap::new()),
        super::super::key("analysis", &[], &inputs)
    );
}

#[tokio::test]
async fn intermediate_replacement_cannot_hide_changed_contents_from_historical_target_reuse() {
    let workspace = TempDir::new().unwrap();
    let cache = struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
    let target = target("apps/consumer", "consumer");
    let output = ".struo/out/consumer/result";
    std::fs::create_dir_all(workspace.path().join(".struo/out/consumer")).unwrap();
    std::fs::write(workspace.path().join(output), b"poisoned downstream result").unwrap();
    let actions = vec![(
        "transform".to_string(),
        Digest::of_bytes(b"unchanged transform action"),
    )];
    let mut poisoned = BTreeMap::from([(
        "gen".to_string(),
        available(b"old transformed manifest text"),
    )]);
    let old_key = super::super::key("analysis", &actions, &poisoned);
    let reopened = round_trip(&workspace, |outcomes| {
        let mut stored = outcome(&[output]);
        stored.result.outputs.insert(
            output.to_string(),
            Digest::of_bytes(b"poisoned downstream result"),
        );
        outcomes.record(
            &target,
            old_key.clone(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &stored,
        );
    });
    let producers = Producers::default();
    producers.record_fingerprint(
        "gen",
        Digest::of_bytes(b"original fingerprint"),
        FingerprintKind::Directory,
        "produce",
    );
    assert!(reopened
        .reuse_with_inputs(
            &target,
            &old_key,
            &changed(&[], &[]),
            &mut poisoned,
            &InputLayers::default(),
            &producers,
            &cache,
            None,
            |_| true
        )
        .await
        .is_some());
    let mut corrected = BTreeMap::from([(
        "gen".to_string(),
        available(b"correct transformed tree contents"),
    )]);
    assert!(!producers.has_fingerprint("gen", corrected["gen"].blob_digest));
    let new_key = super::super::key("analysis", &actions, &corrected);
    assert_ne!(old_key, new_key);
    assert!(reopened
        .reuse_with_inputs(
            &target,
            &new_key,
            &changed(&[], &[]),
            &mut corrected,
            &InputLayers::default(),
            &producers,
            &cache,
            None,
            |_| true,
        )
        .await
        .is_none());
}

/// A record keeps only what the target changed on top of its dependencies,
/// so it does not grow with everything beneath it, and reusing it on the same
/// dependencies gives back exactly what the build left available.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_record_stores_only_what_the_target_changed_on_top_of_its_dependencies() {
    let workspace = TempDir::new().unwrap();
    let cache = struo_cas::CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
    let target = target("apps/tool", "tool");
    let own = |bytes: &[u8]| AvailableInput {
        same_target: true,
        ..available(bytes)
    };
    let mut dependencies = BTreeMap::from([
        ("deps/untouched".to_string(), available(b"untouched")),
        ("deps/replaced".to_string(), available(b"replaced before")),
        ("deps/tree".to_string(), available(b"tree")),
        ("deps/tree/child".to_string(), available(b"child")),
    ]);
    let mut built = outcome(&[]);
    built.provider = serde_json::json!({
        "metadata": "λ\n\"".repeat(3_000),
    })
    .into();
    built.available_inputs = BTreeMap::from([
        ("deps/untouched".to_string(), available(b"untouched")),
        ("deps/replaced".to_string(), own(b"replaced after")),
        ("deps/tree".to_string(), own(b"rewritten tree")),
        ("apps/tool/out".to_string(), own(b"out")),
    ]);
    let snapshot = "apps/tool/intermediate".to_string();
    built.intermediate_outputs.insert(snapshot.clone());
    built
        .result
        .outputs
        .insert(snapshot, Digest::of_bytes(b"snapshot"));
    let key = super::super::key("analysis", &[], &dependencies);
    let reopened = round_trip(&workspace, |outcomes| {
        outcomes.record_with_inputs(
            &target,
            key.clone(),
            &AnalysisObservations::default(),
            &inputs(&[]),
            &dependencies
                .iter()
                .map(|(p, i)| (p.as_str(), *i))
                .collect::<Vec<_>>(),
            &built,
            &struo_frontend::analysis::analysis_resource_pool(),
        );
    });
    let raw = std::fs::read(reopened.record_path(&reopened.stored[&target.label.id])).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("deps/untouched"));
    let record: super::super::Record = serde_json::from_slice(&raw).unwrap();
    let legacy_bytes = serde_json::to_vec(&record).unwrap();
    assert_eq!(raw, legacy_bytes);
    assert_eq!(
        reopened.stored[&target.label.id],
        Digest::of_bytes(&legacy_bytes).to_hex()
    );

    let original_dependencies = dependencies.clone();
    assert!(reopened
        .reuse_with_inputs(
            &target,
            &key,
            &changed(&[], &[]),
            &mut dependencies,
            &InputLayers::default(),
            &Producers::default(),
            &cache,
            None,
            |_| true,
        )
        .await
        .is_none());
    assert_eq!(
        serde_json::to_value(&dependencies).unwrap(),
        serde_json::to_value(&original_dependencies).unwrap()
    );
    cache.put_blob(b"snapshot").await.unwrap();
    let reused = reopened
        .reuse_with_inputs(
            &target,
            &key,
            &changed(&[], &[]),
            &mut dependencies,
            &InputLayers::default(),
            &Producers::default(),
            &cache,
            None,
            |_| true,
        )
        .await
        .expect("an untouched target is reused");
    let engine = struo_frontend::analysis::AnalysisEngine::from_source("").unwrap();
    let consumer_key = |provider| {
        engine
            .analysis_key(
                &target,
                workspace.path(),
                &[provider],
                &BTreeMap::new(),
                "build",
                "executable",
            )
            .unwrap()
    };
    assert_eq!(
        consumer_key(built.provider.clone()),
        consumer_key(reused.provider.clone())
    );
    let summary = |inputs: &BTreeMap<String, AvailableInput>| {
        inputs
            .iter()
            .map(|(path, input)| (path.clone(), input.blob_digest, input.same_target))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        summary(&reused.available_inputs),
        summary(&built.available_inputs)
    );
    assert!(reused
        .available_inputs
        .values()
        .all(|input| !input.materialized));

    let dependency_layers = InputLayers::new(vec![crate::analysis::InputLayer::whole(
        &original_dependencies,
    )]);
    let borrowed = dependency_layers.flatten_borrowed();
    assert_eq!(
        super::super::key_borrowed("analysis", &[], &borrowed),
        super::super::key("analysis", &[], &original_dependencies)
    );
    let unpopulated = reopened
        .reuse_with_borrowed_inputs(
            &target,
            &key,
            &changed(&[], &[]),
            &borrowed,
            &dependency_layers,
            &Producers::default(),
            &cache,
            None,
            false,
            false,
            |_| true,
        )
        .await
        .expect("unpopulated borrowed reuse succeeds");
    let producers = Producers::default();
    let &(path, input) = borrowed.last().unwrap();
    assert!(borrowed.len() > 1);
    producers.record_fingerprint(
        path,
        input.blob_digest,
        FingerprintKind::Directory,
        "produce",
    );
    assert!(reopened
        .reuse_with_borrowed_inputs(
            &target,
            &key,
            &changed(&[], &[]),
            &borrowed,
            &dependency_layers,
            &producers,
            &cache,
            None,
            false,
            false,
            |_| true,
        )
        .await
        .is_none());
    // In this test the record has a removed input ("dep/removed.txt"), so
    // `into_outcome_borrowed` falls back to populating `available_inputs` and
    // clears `input_layer`. Confirm the exact match with `reused`.
    assert_eq!(
        summary(&unpopulated.available_inputs),
        summary(&reused.available_inputs)
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn borrowed_reuse_without_removals_skips_populating_available_inputs() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = struo_cas::CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let target = target("pkg", "lib");
    let sets = TransitiveSets::default();
    let dependency_inputs = BTreeMap::from([
        (
            "dep/a.rlib".to_string(),
            AvailableInput {
                blob_digest: Digest::of_bytes(b"dep-a"),
                same_target: false,
                materialized: true,
            },
        ),
        (
            "dep/b.rlib".to_string(),
            AvailableInput {
                blob_digest: Digest::of_bytes(b"dep-b"),
                same_target: false,
                materialized: false,
            },
        ),
    ]);
    let mut built = outcome(&["out/lib.rlib"]);
    built.available_inputs = dependency_inputs.clone();
    built.available_inputs.insert(
        "out/lib.rlib".to_string(),
        AvailableInput {
            blob_digest: Digest::of_bytes(b"out-lib"),
            same_target: true,
            materialized: true,
        },
    );
    std::fs::create_dir_all(workspace.path().join("out")).unwrap();
    std::fs::write(workspace.path().join("out/lib.rlib"), b"out-lib").unwrap();

    let action_digests = vec![("dep".to_string(), Digest::of_bytes(b"dep-action"))];
    let outcome_key = super::super::key("analysis", &action_digests, &dependency_inputs);
    let recorded = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        sets.clone(),
    );
    recorded.record_with_inputs(
        &target,
        outcome_key.clone(),
        &AnalysisObservations::default(),
        &struo_frontend::analysis::DeclaredInputs::default(),
        &dependency_inputs
            .iter()
            .map(|(p, i)| (p.as_str(), *i))
            .collect::<Vec<_>>(),
        &built,
        &struo_frontend::analysis::analysis_resource_pool(),
    );
    recorded.save(Some(&position()));

    let reopened = TargetOutcomes::open(
        workspace.path(),
        "build",
        SandboxMode::Off,
        "",
        Some(&position()),
        sets,
    );
    let dependency_layers =
        InputLayers::new(vec![crate::analysis::InputLayer::whole(&dependency_inputs)]);
    let borrowed = dependency_layers.flatten_borrowed();
    assert_eq!(
        super::super::key_borrowed("analysis", &action_digests, &borrowed),
        outcome_key
    );
    let reused = reopened
        .reuse_with_borrowed_inputs(
            &target,
            &outcome_key,
            &changed(&[], &[]),
            &borrowed,
            &dependency_layers,
            &Producers::default(),
            &cache,
            None,
            false,
            false,
            |_| true,
        )
        .await
        .expect("borrowed reuse succeeds");
    assert!(reused.available_inputs.is_empty());
    let flat = InputLayers::new(vec![reused
        .input_layer
        .expect("borrowed reuse keeps input_layer")])
    .flatten();
    assert_eq!(flat.len(), 3);
    assert_eq!(flat["dep/a.rlib"].blob_digest, Digest::of_bytes(b"dep-a"));
    assert_eq!(flat["dep/b.rlib"].blob_digest, Digest::of_bytes(b"dep-b"));
    assert_eq!(
        flat["out/lib.rlib"].blob_digest,
        Digest::of_bytes(b"out-lib")
    );
    assert!(flat.values().all(|input| !input.materialized));
}

#[test]
fn key_borrowed_split_matches_key_borrowed_across_order_and_duplicates() {
    let d1 = Digest::of_bytes(b"a1");
    let d2 = Digest::of_bytes(b"a2");
    let d3 = Digest::of_bytes(b"a3");
    let d4 = Digest::of_bytes(b"a4");
    let inputs = [(
        "out/lib.rlib",
        AvailableInput {
            blob_digest: Digest::of_bytes(b"lib"),
            same_target: false,
            materialized: false,
        },
    )];

    // Unsorted direct + overlapping duplicate in sorted definition_deps.
    let direct = vec![
        ("z_dep".to_string(), d3),
        ("m_dep".to_string(), d2),
        ("a_dep".to_string(), d1),
    ];
    let defs_sorted = vec![
        ("b_dep".to_string(), d4),
        ("m_dep".to_string(), d2),
        ("y_dep".to_string(), d1),
    ];
    let mut defs_unsorted = defs_sorted.clone();
    defs_unsorted.reverse();

    let mut combined = direct.clone();
    combined.extend(defs_sorted.iter().cloned());

    let expected = key_borrowed("analysis-key", &combined, &inputs);
    assert_eq!(
        key_borrowed_split("analysis-key", &direct, &defs_sorted, true, &inputs),
        expected
    );
    assert_eq!(
        key_borrowed_split("analysis-key", &direct, &defs_unsorted, false, &inputs),
        expected
    );
    // Empty halves also match.
    assert_eq!(
        key_borrowed_split("analysis-key", &[], &defs_sorted, true, &inputs),
        key_borrowed("analysis-key", &defs_sorted, &inputs)
    );
    assert_eq!(
        key_borrowed_split("analysis-key", &direct, &[], true, &inputs),
        key_borrowed("analysis-key", &direct, &inputs)
    );
}
