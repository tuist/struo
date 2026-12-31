use serde_json::json;
use struo_frontend::analysis::{AnalysisObservations, AnalysisResult, TransitiveSets};
use tempfile::TempDir;

use super::AnalysisMemo;

fn analysis(observations: AnalysisObservations) -> AnalysisResult {
    AnalysisResult {
        actions: Vec::new(),
        provider: json!({"binary": "app"}),
        declared_outputs: vec![".struo/out/app/app".to_string()],
        observations,
    }
}

fn recorded(entries: Vec<struo_frontend::analysis::Observation>) -> AnalysisObservations {
    let mut observations = AnalysisObservations::default();
    for entry in entries {
        observations.push_for_test(entry);
    }
    observations
}

#[test]
fn executable_identity_is_optional_and_independent_of_memoization_policy() {
    let workspace = TempDir::new().unwrap();
    let mut memo = AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        &workspace.path().join("cache"),
    );
    memo.executable_identity = Some("binary-identity".to_owned());
    memo.enabled = false;
    assert!(!memo.is_enabled());
    assert_eq!(memo.executable_identity(), Some("binary-identity"));
    memo.executable_identity = None;
    assert_eq!(memo.executable_identity(), None);
}

#[cfg(unix)]
#[test]
fn a_stored_analysis_survives_a_fresh_checkout_with_its_recorded_answers() {
    let workspace = TempDir::new().unwrap();
    let cache = TempDir::new().unwrap();
    let memo = AnalysisMemo::open(workspace.path(), TransitiveSets::default(), cache.path());
    let observations = recorded(vec![struo_frontend::analysis::Observation::Env {
        name: "SDKROOT".to_string(),
        value: Some("/sdk".to_string()),
    }]);

    let mut original = analysis(observations.clone());
    original.provider = json!({"binary": "app", "metadata": "λ\n\"".repeat(3_000)});
    memo.write("abcdef", &mut original);
    std::fs::remove_dir_all(workspace.path()).unwrap();
    std::fs::create_dir(workspace.path()).unwrap();
    let fresh = AnalysisMemo::open(workspace.path(), TransitiveSets::default(), cache.path());
    let mut result = fresh
        .read("abcdef")
        .expect("the cache outlives the checkout");
    let empty_cache = TempDir::new().unwrap();
    assert!(AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        empty_cache.path()
    )
    .read("abcdef")
    .is_none());

    assert_eq!(
        result.declared_outputs,
        vec![".struo/out/app/app".to_string()]
    );
    assert_eq!(result.provider, original.provider);
    assert_eq!(result.observations, observations);
    memo.write("abcdef", &mut result);
    assert_eq!(memo.read("abcdef").unwrap().observations, observations);
}

#[test]
fn damaged_provider_descendants_invalidate_actionless_memos_and_can_be_repaired() {
    use std::collections::BTreeMap;

    use struo_frontend::analysis::AnalysisEngine;
    use struo_frontend::Target;

    let workspace = TempDir::new().unwrap();
    let source = r#"
def _impl(ctx):
    leaf = transitive_set(direct = ["leaf"])
    return {"set": transitive_set(direct = ["root"], transitive = [leaf])}
custom = {"_struo_target_kind": True, "kind": "custom", "impl": _impl}
"#;
    let target = struo_frontend::graph_from_targets(&[Target {
        package: String::new(),
        kind: "custom".to_owned(),
        name: "producer".to_owned(),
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
    }])
    .remove(0);
    let open = || {
        let mut memo = AnalysisMemo::open(
            workspace.path(),
            TransitiveSets::default(),
            &workspace.path().join("cache"),
        );
        memo.enabled = true;
        memo
    };
    for corrupt in [false, true] {
        let mut result = AnalysisEngine::from_source(source)
            .unwrap()
            .analyze_target(&target, workspace.path(), &[])
            .unwrap();
        assert!(result.actions.is_empty());
        open().write("abcdef", &mut result);
        assert!(open().read("abcdef").is_some());
        let hex = result.provider["set"]["$struo_transitive_set"]
            .as_str()
            .unwrap();
        let root = workspace
            .path()
            .join(".struo/transitive-sets")
            .join(&hex[..2])
            .join(format!("{hex}.json"));
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&root).unwrap()).unwrap();
        let child = stored["children"][0].as_str().unwrap();
        let child = workspace
            .path()
            .join(".struo/transitive-sets")
            .join(&child[..2])
            .join(format!("{child}.json"));
        if corrupt {
            std::fs::write(&child, b"{}").unwrap();
        } else {
            std::fs::remove_file(&child).unwrap();
        }
        assert!(root.is_file());
        assert!(open().read("abcdef").is_none());
        AnalysisEngine::from_source(source)
            .unwrap()
            .analyze_target(&target, workspace.path(), &[])
            .unwrap();
        assert!(open().read("abcdef").is_some());
    }
}

#[test]
fn an_analysis_that_read_something_undescribable_is_not_stored() {
    let workspace = TempDir::new().unwrap();
    let memo = AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        &workspace.path().join("cache"),
    );
    let mut observations = AnalysisObservations::default();
    observations.mark_incomplete_for_test();

    memo.write("abcdef", &mut analysis(observations));

    assert!(
        memo.read("abcdef").is_none(),
        "an analysis whose answers cannot be checked must never be stored"
    );
}

#[cfg(unix)]
#[test]
fn a_record_written_by_another_schema_is_ignored() {
    let workspace = TempDir::new().unwrap();
    let memo = AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        &workspace.path().join("cache"),
    );
    memo.write("abcdef", &mut analysis(AnalysisObservations::default()));
    let path = memo.path("abcdef");
    let raw = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        raw.replace(super::SCHEMA, "struo.analysis-memo.from-the-future"),
    )
    .unwrap();

    assert!(memo.read("abcdef").is_none());
}

#[cfg(unix)]
#[test]
fn records_are_kept_apart_by_name() {
    let workspace = TempDir::new().unwrap();
    let memo = AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        &workspace.path().join("cache"),
    );
    let mut other = analysis(AnalysisObservations::default());
    other.declared_outputs = vec![".struo/out/other/other".to_string()];

    memo.write("aaaaaa", &mut analysis(AnalysisObservations::default()));
    memo.write("bbbbbb", &mut other);

    assert_eq!(
        memo.read("aaaaaa").unwrap().declared_outputs,
        vec![".struo/out/app/app".to_string()]
    );
    assert_eq!(
        memo.read("bbbbbb").unwrap().declared_outputs,
        vec![".struo/out/other/other".to_string()]
    );
}

#[cfg(unix)]
#[test]
fn write_file_actions_roundtrip_via_binary_payload_framing() {
    use struo_frontend::analysis::{DeclaredAction, DeclaredActionOperation};

    let workspace = TempDir::new().unwrap();
    let memo = AnalysisMemo::open(
        workspace.path(),
        TransitiveSets::default(),
        &workspace.path().join("cache"),
    );
    let payload: Vec<u8> = (0..65_536u32).map(|i| (i % 251) as u8).collect();
    let mut action: DeclaredAction = serde_json::from_value(json!({
        "outputs": [".struo/out/blob.bin"]
    }))
    .unwrap();
    action.operation = Some(DeclaredActionOperation::WriteFile {
        path: ".struo/out/blob.bin".to_string(),
        bytes: payload.clone(),
    });
    let mut record = analysis(AnalysisObservations::default());
    record.actions = vec![action];

    memo.write("binrec", &mut record);
    // Caller's in-memory action must keep its original bytes intact.
    let Some(DeclaredActionOperation::WriteFile { bytes, .. }) = &record.actions[0].operation
    else {
        panic!("expected WriteFile action");
    };
    assert_eq!(bytes, &payload);

    // Stored file must be close to raw payload size (not 3-4x JSON integer array).
    let path = memo.path("binrec");
    let raw = std::fs::read(&path).unwrap();
    assert!(raw.starts_with(super::BINARY_MAGIC));
    assert!(
        raw.len() < payload.len() + 2048,
        "binary framing should avoid JSON byte-array expansion: {} bytes for {} payload",
        raw.len(),
        payload.len()
    );

    let loaded = memo.read("binrec").expect("binary memo roundtrips");
    let Some(DeclaredActionOperation::WriteFile {
        path: loaded_path,
        bytes: loaded_bytes,
    }) = &loaded.actions[0].operation
    else {
        panic!("expected WriteFile action");
    };
    assert_eq!(loaded_path, ".struo/out/blob.bin");
    assert_eq!(loaded_bytes, &payload);

    // Truncated binary memo must safely return None.
    std::fs::write(&path, &raw[..raw.len() - 10]).unwrap();
    assert!(memo.read("binrec").is_none());
}
