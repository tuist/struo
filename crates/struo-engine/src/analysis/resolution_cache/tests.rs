use std::collections::{BTreeMap, BTreeSet};

use struo_frontend::{ResolutionRecord, ResolverInputs};

use super::touched;

fn record(package: &str, patterns: &[&str], paths: &[&str]) -> ResolutionRecord {
    ResolutionRecord {
        resolvers: vec![ResolverInputs {
            package: package.to_string(),
            patterns: patterns.iter().map(|value| (*value).to_string()).collect(),
            excludes: Vec::new(),
            paths: paths.iter().map(|value| (*value).to_string()).collect(),
        }],
        observations: struo_frontend::analysis::AnalysisObservations::default(),
        loading: None,
        bare_builds: BTreeMap::new(),
    }
}

fn changed(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn resolution_key_distinguishes_active_and_deferred_seeds() {
    let workspace = tempfile::TempDir::new().unwrap();
    let target = struo_frontend::Target {
        package: String::new(),
        kind: "script".to_string(),
        name: "build".to_string(),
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
    let seeds = [target];
    let key = |active: &[struo_frontend::Target],
               deferred: &[struo_frontend::Target],
               requested: &[String]| {
        super::key(
            "module",
            workspace.path(),
            struo_cas::Digest::of_bytes(b"configuration"),
            "executable",
            struo_frontend::analysis::LocalStateUse::Never,
            &[active, deferred],
            requested,
        )
        .unwrap()
    };
    assert_ne!(key(&seeds, &[], &[]), key(&[], &seeds, &[]));
    assert_ne!(
        key(&seeds, &[], &[]),
        key(&seeds, &[], &["app".to_string()])
    );
    assert_eq!(
        key(
            &seeds,
            &[],
            &["b".to_string(), "a".to_string(), "a".to_string()]
        ),
        key(&seeds, &[], &["a".to_string(), "b".to_string()])
    );
}

#[test]
fn a_stored_graph_round_trips_and_is_invalidated_by_manifest_changes() {
    let workspace = tempfile::TempDir::new().unwrap();
    let cache = super::ResolutionCache {
        path: workspace.path().join(".struo/resolution.json"),
        meta_path: workspace.path().join(".struo/resolution.meta.json"),
        enabled: true,
    };
    let position = struo_session::commands::change_tracker::ChangePosition {
        instance_id: "tracker".to_string(),
        source_generation: 3,
        output_generation: 7,
    };
    let graph = struo_frontend::graph_from_targets(&[struo_frontend::Target {
        package: "app".to_string(),
        kind: "script".to_string(),
        name: "build".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: vec!["src/**".to_string()],
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::from([(
            "metadata".to_string(),
            struo_frontend::AttrValue::String("λ\n\"".repeat(3_000)),
        )]),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    }]);
    let record = record("", &["project.lock"], &["project.lock"]);
    cache.store("graph-key", Some(&position), &graph, &record);
    let analyzer = struo_frontend::analysis::AnalysisEngine::from_source("").unwrap();
    let changes = |sources| super::KnownChanges::Since {
        position: Some(position.clone()),
        sources: Some(sources),
        outputs: Some(BTreeSet::new()),
    };
    assert_eq!(
        cache.reuse(
            &analyzer,
            workspace.path(),
            "graph-key",
            &changes(changed(&["app/src/main"]))
        ),
        Some(graph)
    );
    assert!(cache
        .reuse(
            &analyzer,
            workspace.path(),
            "other-key",
            &changes(BTreeSet::new())
        )
        .is_none());
    assert!(cache
        .reuse(
            &analyzer,
            workspace.path(),
            "graph-key",
            &changes(changed(&["project.lock"]))
        )
        .is_none());
}

#[test]
fn graph_reuse_needs_source_history_but_not_output_history() {
    use crate::analysis::known_changes;
    use struo_session::commands::change_tracker::{ChangePosition, ChangeSnapshot};

    let workspace = tempfile::TempDir::new().unwrap();
    let cache = super::ResolutionCache {
        path: workspace.path().join(".struo/resolution.json"),
        meta_path: workspace.path().join(".struo/resolution.meta.json"),
        enabled: true,
    };
    let position = ChangePosition {
        instance_id: "tracker".to_owned(),
        source_generation: 1,
        output_generation: 1,
    };
    cache.store(
        "graph-key",
        Some(&position),
        &[],
        &record("", &["project.lock"], &["project.lock"]),
    );
    let analyzer = struo_frontend::analysis::AnalysisEngine::from_source("").unwrap();
    for (source_changes, reusable) in [
        (Some(vec!["src/main".to_owned()]), true),
        (Some(vec!["project.lock".to_owned()]), false),
        (None, false),
    ] {
        let snapshot = ChangeSnapshot {
            position: ChangePosition {
                source_generation: 2,
                output_generation: 20_000,
                ..position.clone()
            },
            source_changes,
            output_changes: None,
        };
        let changes = known_changes(Some(&snapshot), Some(&position));
        assert_eq!(
            cache
                .reuse(&analyzer, workspace.path(), "graph-key", &changes)
                .is_some(),
            reusable
        );
    }
}

#[test]
fn an_edited_source_file_does_not_touch_the_derivation() {
    let record = record(
        "",
        &["Cargo.lock", "**/Cargo.toml"],
        &["Cargo.toml", "Cargo.lock"],
    );

    assert!(!touched(&record, &changed(&["crates/core/main.rs"])));
}

#[test]
fn editing_a_file_the_derivation_read_touches_it() {
    let record = record(
        "",
        &["Cargo.lock", "**/Cargo.toml"],
        &["Cargo.toml", "Cargo.lock"],
    );

    assert!(touched(&record, &changed(&["Cargo.lock"])));
}

/// The case a list of read files misses on its own: a manifest that did not
/// exist when the graph was derived is not in the list, and yet it changes what
/// the derivation would produce.
#[test]
fn a_manifest_that_appears_touches_the_derivation() {
    let record = record(
        "",
        &["Cargo.lock", "**/Cargo.toml"],
        &["Cargo.toml", "Cargo.lock"],
    );

    assert!(touched(&record, &changed(&["crates/new/Cargo.toml"])));
}

#[test]
fn a_resolver_in_a_package_matches_paths_under_that_package() {
    let record = record("apps/tool", &["**/Cargo.toml"], &["Cargo.toml"]);

    assert!(touched(&record, &changed(&["apps/tool/nested/Cargo.toml"])));
    assert!(!touched(&record, &changed(&["apps/other/Cargo.toml"])));
    assert!(
        touched(&record, &changed(&["apps/tool/Cargo.toml"])),
        "the package-relative path a resolver read is named without its package prefix"
    );
}

#[test]
fn nothing_changed_touches_nothing() {
    let record = record("", &["**/Cargo.toml"], &["Cargo.toml"]);

    assert!(!touched(&record, &changed(&[])));
}

#[test]
fn position_sidecar_updates_without_rewriting_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path();
    std::fs::create_dir_all(workspace.join(".struo")).unwrap();
    let position_a = struo_session::commands::change_tracker::ChangePosition {
        instance_id: "tracker-1".to_string(),
        source_generation: 5,
        output_generation: 2,
    };
    let position_b = struo_session::commands::change_tracker::ChangePosition {
        instance_id: "tracker-1".to_string(),
        source_generation: 12,
        output_generation: 4,
    };
    let meta = super::ValidatedMeta {
        key: "res-key-1".to_string(),
        digest: struo_cas::Digest::of_bytes(b"meta-body"),
    };

    let cache = super::ResolutionCache::open(workspace);
    cache.record_meta_position(&meta, &position_b);
    assert!(cache.meta_position_matches(&meta.key, meta.digest, &position_b));
    assert!(!cache.meta_position_matches(&meta.key, meta.digest, &position_a));
    assert!(!cache.meta_position_matches("other-key", meta.digest, &position_b));
}
