use super::graph_tools::{
    graph_tool_cache_fingerprint, graph_tool_cache_path_from, graph_tool_paths_fingerprint,
    read_graph_tool_cache_at, write_graph_tool_cache_at,
};
use super::source_digest_cache::KnownChanges;
use super::*;

use struo_frontend::{AttrValue, TargetLabel, Verb};

static GRAPH_TEST_PRELUDE: &str = r#"
def target_kind(kind = None, impl = None):
    return {"_struo_target_kind": True, "kind": kind, "impl": impl}

def _impl(ctx):
    out = declare_output(ctx["label"]["name"] + "-" + ctx["verb"] + ".txt")
    srcs = glob(ctx["srcs"])
    if "script" in ctx["attr"]:
        run_action(
            argv = ["/bin/sh", "-c", ctx["attr"]["script"], "sh", out],
            inputs = srcs,
            outputs = [out],
            cacheable = not ("uncacheable" in ctx["attr"]),
            identifier = ctx["label"]["name"] + "-" + ctx["verb"],
        )
        return {"target": ctx["label"]["name"], "out": out, "user_command": "user_command" in ctx["attr"]}

    if ctx["attr"].get("read_dependency_output"):
        run_action(
            argv = ["/bin/sh", "-c", "cat \"$1\" > \"$2\"", "sh", ctx["deps"][0]["out"], out],
            inputs = [ctx["deps"][0]["out"]],
            outputs = [out],
            identifier = ctx["label"]["name"] + "-dependency-output",
        )
    elif ctx["verb"] == "test":
        run_action(
            argv = ["/bin/sh", "-c", "printf test > \"$1\"", "sh", out],
            outputs = [out],
            identifier = ctx["label"]["name"] + "-test",
        )
    elif len(srcs) > 0:
        run_action(
            argv = ["/bin/sh", "-c", "cat \"$1\" > \"$2\"", "sh", srcs[0], out],
            inputs = srcs,
            outputs = [out],
            identifier = ctx["label"]["name"] + "-build",
        )
    else:
        run_action(
            argv = ["/bin/sh", "-c", "printf " + ctx["label"]["name"] + " > \"$1\"", "sh", out],
            outputs = [out],
            identifier = ctx["label"]["name"] + "-build",
        )
    return {
        "target": ctx["label"]["name"],
        "out": out,
        "default_deps": [dep["target"] for dep in ctx["deps"]],
        "plugin_deps": [dep["target"] for dep in ctx["deps_by_role"].get("plugins") or []],
    }

test_kind = target_kind(impl = _impl)
metadata_kind = target_kind()
"#;

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn dependency_inventory_is_selected_root_scoped_and_survives_cache_hits() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let annotated = |name: &str, deps: &[&str], package: &str, version: &str, source: &str| {
        let mut target = test_target(name, deps, "printf output > \"$1\"");
        target.attrs.insert(
            "_dependency_inventory".into(),
            AttrValue::Map(
                [
                    ("resolver_id", "ab".repeat(32)),
                    ("resolver_family", "fixture.v1".into()),
                    ("namespace", "fixture".into()),
                    ("name", package.into()),
                    ("version", version.into()),
                    ("source_id", source.repeat(32)),
                    (
                        "license_declaration",
                        match version {
                            "2.0.0" => "MIT AND Apache-2.0".into(),
                            "3.0.0" => "x".repeat(1025),
                            _ => "MIT OR Apache-2.0".into(),
                        },
                    ),
                    ("license_provenance", "manifest#license".into()),
                ]
                .into_iter()
                .map(|(key, value)| (key.into(), AttrValue::String(value)))
                .collect(),
            ),
        );
        target
    };
    let mut root = annotated("app", &["v1", "v2", "private", "host"], "", "", "ab");
    root.definition_deps = Arc::new(vec![Arc::new("acquisition".into())]);
    let mut aggregate = annotated("v2", &[], "library", "2.0.0", "cd");
    let package = aggregate.attrs.remove("_dependency_inventory").unwrap();
    aggregate.attrs.insert(
        "_dependency_inventories".into(),
        AttrValue::List(vec![package.clone(), package]),
    );
    let graph = vec![
        root,
        annotated("other-app", &["other"], "", "", "ab"),
        annotated("v1", &[], "library", "1.2.3", "cd"),
        aggregate,
        annotated("private", &[], "library", "1.2.3", "ef"),
        annotated("host", &[], "library", "1.2.3", "cd"),
        annotated("other", &[], "unselected", "3.0.0", "cd"),
        annotated("acquisition", &[], "prefetched", "4.0.0", "cd"),
    ];
    let mut inventories = Vec::new();
    for _ in 0..2 {
        let session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        )
        .with_dependency_reporting(true);
        let (record, _, _) = crate::verb::build_target_deferring(
            workspace.path(),
            &cache,
            &graph[0],
            &session,
            SandboxMode::default(),
        )
        .await
        .unwrap();
        let inventory = record.dependency_inventory.unwrap();
        assert!(inventory.complete);
        assert_eq!(inventory.dependencies.len(), 3);
        for package in &inventory.dependencies {
            let license = package.declared_license.as_ref().unwrap();
            assert_eq!(
                license.declaration,
                if package.version == "2.0.0" {
                    "MIT AND Apache-2.0"
                } else {
                    "MIT OR Apache-2.0"
                }
            );
            assert_eq!(license.provenance, "manifest#license");
        }
        assert!(inventory
            .dependencies
            .iter()
            .all(|package| package.name == "library"));
        assert_eq!(
            inventory
                .dependencies
                .iter()
                .filter(|package| package.version == "1.2.3")
                .count(),
            2
        );
        assert_eq!(
            inventory
                .dependencies
                .iter()
                .filter(|package| package.version == "2.0.0")
                .count(),
            1
        );
        inventories.push(inventory.dependencies);
        let (record, _, _) = crate::verb::build_target_deferring(
            workspace.path(),
            &cache,
            &graph[1],
            &session,
            SandboxMode::default(),
        )
        .await
        .unwrap();
        let inventory = record.dependency_inventory.unwrap();
        assert_eq!(inventory.dependencies.len(), 1);
        assert_eq!(inventory.dependencies[0].name, "unselected");
        assert!(inventory.complete);
        assert!(inventory.dependencies[0].declared_license.is_none());
    }
    assert_eq!(inventories[0], inventories[1]);
    for complete in ["false", "invalid"] {
        let mut targets = graph.clone();
        let AttrValue::Map(record) = targets[0].attrs.get_mut("_dependency_inventory").unwrap()
        else {
            unreachable!()
        };
        record.insert("complete".into(), AttrValue::String(complete.into()));
        for _ in 0..2 {
            let session = BuildSession::new_with_analyzer(
                workspace.path(),
                &cache,
                targets.clone(),
                AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
                SandboxMode::default(),
            )
            .with_dependency_reporting(true);
            let (record, _, _) = crate::verb::build_target_deferring(
                workspace.path(),
                &cache,
                &targets[0],
                &session,
                SandboxMode::default(),
            )
            .await
            .unwrap();
            let inventory = record.dependency_inventory.unwrap();
            assert!(!inventory.complete);
            assert_eq!(inventory.dependencies.len(), 3);
            assert!(session.collect_dependencies("other-app").complete);
        }
    }
    for malformed in [false, true] {
        let mut targets = graph.clone();
        let AttrValue::List(records) = targets[3].attrs.get_mut("_dependency_inventories").unwrap()
        else {
            unreachable!()
        };
        let AttrValue::Map(conflicting) = &mut records[1] else {
            unreachable!()
        };
        conflicting.insert(
            "license_declaration".into(),
            AttrValue::String("BSD-2-Clause".into()),
        );
        if malformed {
            records.push(AttrValue::String("not a dependency record".into()));
        }
        let session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            targets,
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        );
        let inventory = session.collect_dependencies("v2");
        assert_eq!(inventory.complete, !malformed);
        assert_eq!(inventory.dependencies.len(), 1);
        assert_eq!(inventory.dependencies[0].version, "2.0.0");
        assert!(inventory.dependencies[0].declared_license.is_none());
    }
}

fn test_target(name: &str, deps: &[&str], script: impl Into<String>) -> GraphTarget {
    target_with_verbs(
        name,
        deps,
        &[],
        &["build"],
        [("script".to_string(), AttrValue::String(script.into()))],
    )
}

fn target_of_kind(
    kind: &str,
    name: &str,
    deps: &[&str],
    srcs: &[&str],
    verbs: &[&str],
    attrs: impl IntoIterator<Item = (String, AttrValue)>,
) -> GraphTarget {
    let mut target = target_with_verbs(name, deps, srcs, verbs, attrs);
    target.kind = kind.to_string();
    target
}

fn target_with_verbs(
    name: &str,
    deps: &[&str],
    srcs: &[&str],
    verbs: &[&str],
    attrs: impl IntoIterator<Item = (String, AttrValue)>,
) -> GraphTarget {
    GraphTarget {
        deferred: None,
        definition_deps: std::sync::Arc::default(),
        generated_by: None,
        label: TargetLabel {
            package: String::new(),
            name: name.to_string(),
            id: name.to_string(),
        },
        kind: "test_kind".to_string(),
        deps: deps.iter().map(|dep| (*dep).to_string()).collect(),
        dependency_edges: BTreeMap::new(),
        srcs: srcs.iter().map(|src| (*src).to_string()).collect(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: attrs.into_iter().collect(),
        verbs: verbs
            .iter()
            .map(|verb| Verb {
                name: (*verb).to_string(),
                output_groups: Vec::new(),
                requires_outputs: Vec::new(),
            })
            .collect(),
        providers: Vec::new(),
        tools: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn graph_targets_with_loading_diagnostics_cannot_execute() {
    let mut target = target_with_verbs("Unavailable", &[], &[], &["build"], []);
    target.diagnostics.push(
        struo_frontend::Diagnostic::new(
            "required_tool_not_found",
            "`example-tool` not found on PATH",
        )
        .with_target("Unavailable")
        .with_repair("Install the required tool"),
    );

    let error = ensure_graph_target_valid(&target).unwrap_err();
    let failure = error
        .downcast_ref::<struo_frontend::analysis::AnalysisFailure>()
        .expect("structured graph loading failure");

    assert_eq!(failure.diagnostic.code, "required_tool_not_found");
    assert_eq!(failure.diagnostic.target.as_deref(), Some("Unavailable"));
}

#[tokio::test]
async fn graph_tool_resolution_defers_to_host_path_without_mise_config() {
    let workspace = tempfile::tempdir().unwrap();
    let mut target = target_with_verbs("Tool", &[], &[], &["build"], []);
    target.tools.push(struo_frontend::ToolRequirement {
        name: "rust".to_string(),
        executables: vec!["rustc".to_string(), "cargo".to_string()],
        expose: Vec::new(),
    });

    let paths = resolve_graph_tools(workspace.path(), &[target])
        .await
        .unwrap();

    // Without a mise config the workspace relies on the host toolchain.
    // Returning no resolved paths keeps `host_which` walking `PATH` (and
    // verifying existence) rather than short-circuiting to a bare name.
    assert!(paths.paths.is_empty());
}

#[test]
fn graph_tool_cache_reuses_existing_paths_for_unchanged_configuration() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(
        workspace.path().join("mise.toml"),
        "[tools]\nnode = \"26\"\n",
    )
    .unwrap();
    let executable = workspace.path().join("tools/node");
    std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
    std::fs::write(&executable, b"node").unwrap();
    std::thread::sleep(struo_host_tree::SETTLE_WINDOW * 2);
    let tools = vec!["node".to_string()];
    let executables = vec!["node".to_string()];
    let fingerprint = graph_tool_cache_fingerprint(workspace.path(), &tools, &executables).unwrap();
    let paths = BTreeMap::from([("node".to_string(), executable.display().to_string())]);
    let commands = vec![CachedToolCommand {
        argv: vec!["node".to_string(), "--version".to_string()],
        env: BTreeMap::new(),
        cwd: None,
        merge_stderr: false,
        output: "v26".to_string(),
    }];

    let cache_path = workspace.path().join("tool-cache.json");
    write_graph_tool_cache_at(&cache_path, fingerprint, &paths, &commands).unwrap();

    let cached = read_graph_tool_cache_at(&cache_path, fingerprint).unwrap();
    assert_eq!(cached.paths, paths);
    assert_eq!(cached.commands, commands);
}

#[test]
fn graph_tool_cache_invalidates_configuration_and_missing_executables() {
    let workspace = tempfile::tempdir().unwrap();
    let config = workspace.path().join("mise.toml");
    std::fs::write(&config, "[tools]\nnode = \"25\"\n").unwrap();
    let executable = workspace.path().join("tools/node");
    std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
    std::fs::write(&executable, b"node").unwrap();
    let tools = vec!["node".to_string()];
    let executables = vec!["node".to_string()];
    let first = graph_tool_cache_fingerprint(workspace.path(), &tools, &executables).unwrap();
    let paths = BTreeMap::from([("node".to_string(), executable.display().to_string())]);
    let cache_path = workspace.path().join("tool-cache.json");
    write_graph_tool_cache_at(&cache_path, first, &paths, &[]).unwrap();

    std::fs::write(&config, "[tools]\nnode = \"26\"\n").unwrap();
    let second = graph_tool_cache_fingerprint(workspace.path(), &tools, &executables).unwrap();
    assert_ne!(first, second);
    assert!(read_graph_tool_cache_at(&cache_path, second).is_none());

    write_graph_tool_cache_at(&cache_path, second, &paths, &[]).unwrap();
    std::fs::write(executable, b"changed node binary").unwrap();
    assert!(read_graph_tool_cache_at(&cache_path, second).is_none());
}

#[cfg(unix)]
#[test]
fn graph_tool_identity_detects_same_length_rewrites_with_restored_mtime() {
    let workspace = tempfile::tempdir().unwrap();
    let tool = workspace.path().join("tool");
    std::fs::write(&tool, b"aaaa").unwrap();
    let modified = std::fs::metadata(&tool).unwrap().modified().unwrap();
    let paths = BTreeMap::from([("tool".to_owned(), tool.display().to_string())]);
    let before = graph_tool_paths_fingerprint(&paths).unwrap();
    std::fs::write(&tool, b"bbbb").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&tool)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_ne!(before, graph_tool_paths_fingerprint(&paths).unwrap());
}

#[cfg(unix)]
#[test]
fn graph_tool_cache_rejects_mise_shim_paths() {
    use std::os::unix::fs::symlink;

    let workspace = tempfile::tempdir().unwrap();
    let mise = workspace.path().join("mise");
    std::fs::write(&mise, b"mise").unwrap();
    let shim = workspace.path().join("probe");
    symlink(&mise, &shim).unwrap();
    let paths = BTreeMap::from([("probe".to_string(), shim.display().to_string())]);

    assert!(graph_tool_paths_fingerprint(&paths).is_none());
}

#[test]
fn graph_tool_cache_path_is_host_cached_and_workspace_scoped() {
    let cache_home = Path::new("/cache/struo/toolchains");
    let first = graph_tool_cache_path_from(cache_home, Path::new("/workspaces/first"));
    let second = graph_tool_cache_path_from(cache_home, Path::new("/workspaces/second"));

    assert!(first.starts_with(cache_home));
    assert_eq!(
        first.extension().and_then(|value| value.to_str()),
        Some("json")
    );
    assert_ne!(first, second);
}

#[test]
fn reachable_analysis_deps_walks_only_analysis_backed_direct_deps() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_with_verbs(
            "Root",
            &["DirectAnalysis", "DirectMetadata"],
            &[],
            &["test"],
            [],
        ),
        target_with_verbs(
            "DirectAnalysis",
            &["TransitiveAnalysis"],
            &[],
            &["build"],
            [],
        ),
        target_with_verbs("TransitiveAnalysis", &[], &[], &["build"], []),
        target_of_kind(
            "metadata_kind",
            "DirectMetadata",
            &["HiddenAnalysis"],
            &[],
            &["build"],
            [],
        ),
        target_with_verbs("HiddenAnalysis", &[], &[], &["build"], []),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let reachable = session.reachable_analysis_deps(&graph[0]).unwrap();

    assert!(reachable.contains("DirectAnalysis"));
    assert!(reachable.contains("TransitiveAnalysis"));
    assert!(!reachable.contains("DirectMetadata"));
    assert!(!reachable.contains("HiddenAnalysis"));
}

#[tokio::test]
async fn legacy_verb_uses_the_sessions_invocation_budget() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![target_of_kind(
        "metadata_kind",
        "Root",
        &[],
        &[],
        &["build"],
        [],
    )];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::Off,
    )
    .with_resource_limits(ResourceLimits::new(1, 64 * 1024 * 1024));
    assert!(Arc::ptr_eq(
        &session.resources,
        session.executor_resources().unwrap().host()
    ));
    assert_eq!(
        session
            .executor_resources()
            .unwrap()
            .host()
            .limits()
            .memory_bytes,
        64 * 1024 * 1024
    );
    let reservation = session
        .resources
        .acquire(struo_core::ResourceRequest::default())
        .await;
    let mut run = Box::pin(super::super::verb::run_target_verb(
        workspace.path(),
        &cache,
        &graph[0],
        "build",
        SandboxMode::Off,
        &session,
    ));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), &mut run)
            .await
            .is_err(),
        "legacy verb bypassed shared admission"
    );
    drop(reservation);
    tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn run_with_analysis_returns_none_for_target_kinds_without_implementation() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_of_kind("metadata_kind", "Root", &["Dep"], &[], &["test"], []),
        target_with_verbs("Dep", &[], &[], &["build"], []),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let outcome = session.run_with_analysis(&graph[0], "test").await.unwrap();

    assert!(outcome.is_none());
    assert!(!workspace.path().join(".struo/out/Dep").exists());
}

#[cfg(unix)]
fn parallel_leaf_script(marker: &str, peer: &str, output: &str) -> String {
    format!(
        r#"mkdir -p sync
: > sync/{marker}
i=0
while [ ! -f sync/{peer} ]; do
  i=$((i + 1))
  [ "$i" -le 50 ] || exit 42
  sleep 0.1
done
printf {output} > "$1"
"#
    )
}

#[cfg(unix)]
#[tokio::test]
async fn independent_dependencies_run_in_parallel() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        test_target("Root", &["LeafA", "LeafB"], "printf root > \"$1\""),
        test_target("LeafA", &[], parallel_leaf_script("LeafA", "LeafB", "a")),
        test_target("LeafB", &[], parallel_leaf_script("LeafB", "LeafA", "b")),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let outcome = session
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        outcome.outputs,
        vec![".struo/out/Root/Root-build.txt".to_string()]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn suppressed_root_lifecycle_keeps_dependency_lifecycles_balanced() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        test_target("Root", &["Leaf"], "printf root > \"$1\""),
        test_target("Leaf", &[], "printf leaf > \"$1\""),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let bus = struo_core::RunEventBus::new(64);
    let mut events = bus.subscribe();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    )
    .with_event_bus(bus)
    .suppress_target_lifecycle("Root");

    session
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap();

    let mut planned = Vec::new();
    let mut queued = Vec::new();
    let mut started = Vec::new();
    let mut completed = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            struo_core::RunEvent::GraphPlanned { targets, .. } => {
                assert!(started.is_empty(), "the plan arrives before the work");
                planned.extend(targets.iter().cloned());
            }
            struo_core::RunEvent::TargetQueued { target_id, .. } => queued.push(target_id),
            struo_core::RunEvent::TargetStarted { target_id, .. } => started.push(target_id),
            struo_core::RunEvent::TargetCompleted { target_id, .. } => completed.push(target_id),
            _ => {}
        }
    }

    let edges = planned
        .iter()
        .map(|target| (target.target_id.as_str(), target.deps.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        edges,
        [("Root", vec!["Leaf".to_string()]), ("Leaf", vec![])]
    );
    assert_eq!(queued, ["Leaf"]);
    assert_eq!(started, ["Leaf"]);
    assert_eq!(completed, ["Leaf"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_build_that_starts_over_repeats_only_news() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let runs = || std::fs::read_to_string(workspace.path().join("runs")).unwrap_or_default();
    // What subscribers see of a second run, after a first one built `before`.
    let events = async |before: Option<&str>, after: &str| {
        let bus = struo_core::RunEventBus::new(64);
        let mut events = bus.subscribe();
        let session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            vec![],
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        )
        .with_event_bus(bus);
        let mut context = session.build_context();
        context.producers = context.producers.for_build(true);
        let build = async |script: &str| {
            let inputs = super::scheduler::DependencyInputs {
                providers: Vec::new(),
                providers_by_role: BTreeMap::new(),
                action_digests: Vec::new(),
                definition_action_digests: None,
                input_layers: super::input_layers::InputLayers::default(),
                early_dependencies: false,
            };
            let target = Arc::new(test_target("Leaf", &[], script));
            let _ =
                super::scheduler::build_reporting_failure(context.clone(), target, inputs).await;
        };
        if let Some(script) = before {
            build(script).await;
        }
        context.producers.start_over().await;
        while events.try_recv().is_ok() {}
        build(after).await;
        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(match event {
                struo_core::RunEvent::TargetStarted { .. } => "target started",
                struo_core::RunEvent::ActionCompleted {
                    result: struo_core::TargetResult::Succeeded,
                    ..
                } => "action ran",
                struo_core::RunEvent::ActionCompleted { .. } => "action failed",
                struo_core::RunEvent::TargetCompleted {
                    result: struo_core::TargetResult::Succeeded,
                    ..
                } => "target built",
                struo_core::RunEvent::TargetCompleted { .. } => "target failed",
                _ => continue,
            });
        }
        seen
    };

    let script = "printf leaf > \"$1\"; printf . >> runs";
    assert_eq!(
        events(None, script).await,
        ["target started", "action ran", "target built"]
    );
    assert!(events(Some(script), script).await.is_empty());
    assert_eq!(runs(), ".");
    assert_eq!(
        events(Some(script), "exit 1").await,
        ["action failed", "target started", "target failed"]
    );
}

#[test]
fn a_planned_target_names_the_declared_one_that_generated_it() {
    let targets = [
        ("app", vec!["serde"], None),
        ("serde", vec!["serde_derive"], Some("crates")),
        ("serde_derive", vec!["cyclic"], Some("nested")),
        ("nested", vec![], Some("crates")),
        ("crates", vec![], None),
        ("cyclic", vec![], Some("cyclic")),
    ]
    .into_iter()
    .map(|(name, deps, generated_by)| {
        let mut target = test_target(name, &deps, "");
        target.generated_by = generated_by.map(str::to_string);
        (name.to_string(), Arc::new(target))
    })
    .collect::<HashMap<_, _>>();
    let bus = struo_core::RunEventBus::new(8);
    let mut events = bus.subscribe();
    let reachable = targets.keys().cloned().collect();

    graph_plan::publish(&bus, &targets, &reachable, "app", &HashSet::new());

    let Ok(struo_core::RunEvent::GraphPlanned { targets, .. }) = events.try_recv() else {
        panic!("no plan");
    };
    let owners = targets
        .iter()
        .map(|target| (target.target_id.as_str(), target.generated_by.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        owners,
        [
            ("app", None),
            ("serde", Some("crates")),
            ("serde_derive", Some("crates")),
            ("cyclic", Some("cyclic")),
        ]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_build_reports_the_target_that_broke() {
    let graph = vec![
        test_target("Root", &["Broken"], "printf root > \"$1\""),
        test_target("Broken", &["Leaf"], "exit 3"),
        test_target("Leaf", &[], "printf leaf > \"$1\""),
    ];
    // A run that reports its requested target's failure must not see it twice.
    for (requested, run_reports, expected) in [
        ("Root", true, vec![("Leaf", true), ("Broken", false)]),
        ("Broken", false, vec![("Leaf", true), ("Broken", false)]),
        ("Broken", true, vec![("Leaf", true)]),
    ] {
        let workspace = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let bus = struo_core::RunEventBus::new(64);
        let mut events = bus.subscribe();
        let mut session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        )
        .with_event_bus(bus);
        if run_reports {
            session = session.with_failure_reported_by_run(requested);
        }
        let target = graph.iter().find(|t| t.label.id == requested).unwrap();

        assert!(session.build_with_analysis(target).await.is_err());

        let mut completed = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let struo_core::RunEvent::TargetCompleted {
                target_id, result, ..
            } = event
            {
                completed.push((target_id, result == struo_core::TargetResult::Succeeded));
            }
        }
        let completed = completed
            .iter()
            .map(|(id, passed)| (id.as_str(), *passed))
            .collect::<Vec<_>>();
        assert_eq!(completed, expected);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn output_names_the_target_that_printed_it() {
    for cacheable in [true, false] {
        let mut graph = vec![
            test_target("Root", &["Leaf"], "echo from-root; printf root > \"$1\""),
            test_target("Leaf", &[], "echo from-leaf >&2; printf leaf > \"$1\""),
        ];
        if !cacheable {
            for target in &mut graph {
                target
                    .attrs
                    .insert("uncacheable".to_string(), AttrValue::Bool(true));
            }
        }
        let workspace = tempfile::tempdir().unwrap();
        let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
        let bus = struo_core::RunEventBus::new(64);
        let mut events = bus.subscribe();
        let session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        )
        .with_event_bus(bus.clone())
        .with_output_observer(struo_session::bus_events::BusOutputObserver::new(
            bus, "Root",
        ));

        session.build_with_analysis(&graph[0]).await.unwrap();

        let mut printed = std::collections::BTreeMap::<String, String>::new();
        while let Ok(event) = events.try_recv() {
            if let struo_core::RunEvent::LogChunk {
                target_id, bytes, ..
            } = event
            {
                printed
                    .entry(target_id)
                    .or_default()
                    .push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        assert!(printed["Root"].contains("from-root"), "{printed:?}");
        assert!(!printed["Root"].contains("from-leaf"), "{printed:?}");
        assert!(printed["Leaf"].contains("from-leaf"), "{printed:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_failure_names_the_commands_another_machine_ran() {
    let shared = tempfile::tempdir().unwrap();
    let url = format!("file://{}", shared.path().display());
    // Fails unless this machine ran `Install`, which leaves a tool outside its
    // outputs. `Library` is a restored dependency that no user wrote.
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    // `Install` leaves a tool outside its outputs, which `Test` needs. Nobody
    // wrote `Library`'s command, so it is never blamed.
    let tool = first.path().join("tool");
    let graph = |last: &str| {
        let path = tool.display();
        let install = format!("echo tool > '{path}'; printf install > \"$1\"");
        let mut graph = vec![
            test_target("Test", &["Compile"], format!("cat '{path}' && {last}")),
            test_target(
                "Compile",
                &["Install", "Library"],
                "printf compile > \"$1\"",
            ),
            test_target("Install", &[], install),
            test_target("Library", &[], "printf library > \"$1\""),
        ];
        for target in &mut graph[..3] {
            target
                .attrs
                .insert("user_command".to_string(), AttrValue::Bool(true));
        }
        graph
    };
    let build = |machine: std::path::PathBuf, graph: Vec<GraphTarget>, url: String| async move {
        let store = struo_cas::ObjectStoreRemote::from_url(&url, &BTreeMap::new()).unwrap();
        let cache = CacheProvider::remote(
            machine.join("cache"),
            Arc::new(store),
            struo_cas::RemoteAccess::ReadWrite,
        );
        let workspace = machine.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let bus = struo_core::RunEventBus::new(256);
        let mut events = bus.subscribe();
        let session = BuildSession::new_with_analyzer(
            &workspace,
            &cache,
            graph.clone(),
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        )
        .with_event_bus(bus.clone())
        .with_output_observer(struo_session::bus_events::BusOutputObserver::new(
            bus, "Test",
        ));
        let error = session
            .build_with_analysis(&graph[0])
            .await
            .err()
            .map(|error| format!("{error:#}"));
        let mut printed = String::new();
        while let Ok(event) = events.try_recv() {
            if let struo_core::RunEvent::LogChunk {
                target_id, bytes, ..
            } = event
            {
                assert!(target_id == "Test" || !String::from_utf8_lossy(&bytes).contains("hint:"));
                printed.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        (error, printed)
    };
    let (passed, _) = build(first.path().into(), graph("printf 1 > \"$1\""), url.clone()).await;
    assert_eq!(passed, None);
    // The commands ran here, so the cache explains nothing.
    let (error, printed) = build(first.path().into(), graph("exit 3"), url.clone()).await;
    assert!(!error.unwrap().contains("hint:"));
    assert!(!printed.contains("hint:"));

    std::fs::remove_file(&tool).unwrap();
    let (error, printed) = build(second.path().into(), graph("printf 2 > \"$1\""), url).await;
    let error = error.unwrap();
    for text in [&error, &printed] {
        assert!(
            text.contains("hint: `Install` and `Compile` came from the shared cache"),
            "{text}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn configuration_path_suffix_scopes_build_outputs() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![test_target("Scoped", &[], "printf scoped > \"$1\"")];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE)
        .unwrap()
        .with_configuration(
            struo_frontend::BuildConfiguration::default(),
            "/cfg-abcd1234".to_string(),
        );
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let outcome = session
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        outcome.outputs,
        vec![".struo/out/Scoped/cfg-abcd1234/Scoped-build.txt".to_string()]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cached_dependency_outputs_are_materialized_before_dependents_run() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_with_verbs("Root", &["ConsumerA", "ConsumerB"], &[], &["build"], []),
        target_with_verbs(
            "ConsumerA",
            &["Dependency"],
            &[],
            &["build"],
            [("read_dependency_output".to_string(), AttrValue::Bool(true))],
        ),
        target_with_verbs(
            "ConsumerB",
            &["Dependency"],
            &[],
            &["build"],
            [("read_dependency_output".to_string(), AttrValue::Bool(true))],
        ),
        test_target("Dependency", &[], "printf dependency > \"$1\""),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    session
        .build_with_analysis(&graph[3])
        .await
        .unwrap()
        .unwrap();
    std::fs::remove_file(
        workspace
            .path()
            .join(".struo/out/Dependency/Dependency-build.txt"),
    )
    .unwrap();

    session
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap();

    for consumer in ["ConsumerA", "ConsumerB"] {
        assert_eq!(
            std::fs::read_to_string(
                workspace
                    .path()
                    .join(format!(".struo/out/{consumer}/{consumer}-build.txt"))
            )
            .unwrap(),
            "dependency"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn switching_back_refreshes_an_unused_dependency_output_but_keeps_absent_outputs_lazy() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let output = workspace.path().join(".struo/out/Dep/Dep-build.txt");
    let build = async |version: &str| {
        let graph = vec![
            test_target("Root", &["Dep"], "printf root > \"$1\""),
            test_target("Dep", &[], format!("printf {version} > \"$1\"")),
        ];
        let session = BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            graph.clone(),
            AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap(),
            SandboxMode::default(),
        );
        session
            .build_with_analysis(&graph[0])
            .await
            .unwrap()
            .unwrap();
        session.flush_source_digest_cache();
    };
    build("first").await;
    build("second").await;
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "second");
    build("first").await;
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "first");
    std::fs::remove_file(&output).unwrap();
    build("first").await;
    assert!(!output.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn uncacheable_declared_actions_bypass_action_cache() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![target_with_verbs(
        "Root",
        &[],
        &[],
        &["build"],
        [
            (
                "script".to_string(),
                AttrValue::String("printf x >> side_effect; printf run > \"$1\"".to_string()),
            ),
            ("uncacheable".to_string(), AttrValue::Bool(true)),
        ],
    )];
    // Each build is its own invocation: within one, targets that declare the
    // same uncached action share a single run.
    let build = || async {
        let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
        BuildSession::new_with_analyzer(
            workspace.path(),
            &cache,
            graph.clone(),
            analyzer,
            SandboxMode::default(),
        )
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap()
    };

    let first = build().await;
    let second = build().await;

    assert_eq!(first.cache_tag, "bypass");
    assert_eq!(second.cache_tag, "bypass");
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("side_effect")).unwrap(),
        "xx"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn build_direct_analysis_deps_returns_only_direct_deps_in_declared_order() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_with_verbs("Root", &["Second", "Metadata", "First"], &[], &["test"], []),
        target_with_verbs("Second", &["Shared"], &[], &["build"], []),
        target_of_kind("metadata_kind", "Metadata", &[], &[], &["build"], []),
        target_with_verbs("First", &["Shared"], &[], &["build"], []),
        target_with_verbs("Shared", &[], &[], &["build"], []),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let outcomes = session.build_direct_analysis_deps(&graph[0]).await.unwrap();
    let outcome_ids = outcomes
        .iter()
        .map(|(target_id, _)| target_id.as_str())
        .collect::<Vec<_>>();
    let provider_targets = outcomes
        .iter()
        .map(|(_, outcome)| outcome.provider["target"].as_str().unwrap())
        .collect::<Vec<_>>();

    assert_eq!(outcome_ids, vec!["Second", "First"]);
    assert_eq!(provider_targets, vec!["Second", "First"]);
    assert_eq!(
        outcomes[0].1.outputs,
        vec![".struo/out/Second/Second-build.txt".to_string()]
    );
    assert!(workspace
        .path()
        .join(".struo/out/Shared/Shared-build.txt")
        .is_file());
    assert!(!workspace.path().join(".struo/out/Metadata").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn run_arguments_do_not_invalidate_dependency_build_actions() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_with_verbs("Root", &["Dep"], &[], &["run"], []),
        test_target("Dep", &[], "printf dependency > \"$1\""),
    ];
    let first_analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let first_session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        first_analyzer,
        SandboxMode::default(),
    );
    let first = first_session
        .build_with_analysis(&graph[1])
        .await
        .unwrap()
        .unwrap();

    let run_analyzer = AnalysisEngine::from_source_with_options(
        GRAPH_TEST_PRELUDE,
        AnalysisOptions {
            run_arguments: vec!["serve".to_string()],
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let run_session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        run_analyzer,
        SandboxMode::default(),
    );
    let dependencies = run_session
        .build_direct_analysis_deps(&graph[0])
        .await
        .unwrap();

    assert_eq!(dependencies[0].1.cache_tag, "hit");
    assert_eq!(dependencies[0].1.action_digest, first.action_digest);
}

#[tokio::test]
async fn verb_options_preserve_the_build_analysis_module_identity() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(
        workspace.path().join("module.star"),
        r#"
def _impl(ctx):
    return {"target": ctx["label"]["id"]}

custom = target_kind(
    kind = "custom",
    verbs = [
        verb("build", []),
        verb("run", []),
    ],
    impl = _impl,
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("module.star", "custom")

modules(
    paths = ["module.star"],
)

custom(
    name = "root",
)
"#,
    )
    .unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let resolved = crate::resolve_invocation_configuration(workspace.path(), &[]).unwrap();
    let build_session = BuildSession::load_workspace_with_configuration(
        workspace.path(),
        &cache,
        SandboxMode::default(),
        &resolved,
        &KnownChanges::default(),
    )
    .await
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let run_session = BuildSession::new_with_options(
        workspace.path(),
        &cache,
        graph,
        AnalysisOptions {
            run_arguments: vec!["serve".to_string()],
            ..AnalysisOptions::default()
        },
        SandboxMode::default(),
    )
    .await
    .unwrap();

    assert_eq!(
        run_session.module_source_digest,
        build_session.module_source_digest
    );
}

#[cfg(unix)]
#[tokio::test]
async fn selection_handoff_reuses_resolution_and_rejects_changed_inputs() {
    use std::os::unix::fs::PermissionsExt;

    let workspace = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let probe = external.path().join("probe");
    let counter = external.path().join("counter");
    let state = external.path().join("state");
    std::fs::write(&state, "old").unwrap();
    std::fs::write(
        &probe,
        format!(
            "#!/bin/sh\nprintf x >> '{}'; printf answer\n",
            counter.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let module = workspace.path().join("module.star");
    std::fs::write(&module, format!(r#"
def _resolve(ctx):
    return {{"attrs": {{"answer": host_command([{probe:?}]), "state": host_file_read({state:?})}}}}
def _impl(ctx):
    return {{"answer": ctx["attr"]["answer"], "probe": host_command([{probe:?}]), "state": ctx["attr"]["state"]}}
custom = target_kind(resolver = _resolve, impl = _impl, attrs = [attr("answer", "string"), attr("state", "string")], verbs = [verb("build", [])])
"#, probe = probe.display().to_string(), state = state.display().to_string())).unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("module.star", "custom")

modules(
    paths = ["module.star"],
)

custom(
    name = "root",
)
"#,
    )
    .unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let resolve = || {
        super::super::configuration::resolve(workspace.path(), &ConfigurationOverrides::default())
            .unwrap()
    };
    let mut resolved = resolve();
    resolved
        .prepare_build_selection(workspace.path(), SandboxMode::Off)
        .unwrap();
    let (_, native) = resolved
        .load_graph_with_native_seeds(workspace.path())
        .unwrap();
    assert!(
        native.is_empty(),
        "authored targets must not become native seeds"
    );
    for _ in 0..2 {
        let session = BuildSession::load_workspace_with_configuration(
            workspace.path(),
            &cache,
            SandboxMode::Off,
            &resolved,
            &KnownChanges::Unknown,
        )
        .await
        .unwrap();
        let target = session.target("root").unwrap();
        let result = session.build_with_analysis(target).await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&result.provider).unwrap(),
            serde_json::json!({"answer": "answer", "probe": "answer", "state": "old"})
        );
    }
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "x");
    let mut changed = resolved.clone();
    changed.configuration.tokens.push("different".into());
    assert!(changed.selected_graph(workspace.path()).unwrap().is_none());
    let mut changed = resolved.clone();
    changed.native_deferred_targets = changed
        .workspace_targets_recorded(workspace.path())
        .unwrap()
        .0;
    assert!(changed.selected_graph(workspace.path()).unwrap().is_none());
    let other_workspace = tempfile::tempdir().unwrap();
    assert!(resolved
        .selected_graph(other_workspace.path())
        .unwrap()
        .is_none());

    std::fs::write(&state, "new").unwrap();
    assert!(resolved.selected_graph(workspace.path()).is_err());
    std::fs::write(&state, "old").unwrap();
    assert!(resolved.selected_graph(workspace.path()).unwrap().is_some());
    std::fs::write(&probe, "#!/bin/sh\nprintf changed\n").unwrap();
    assert!(resolved.selected_graph(workspace.path()).is_err());

    let fresh = resolve();
    let graph = fresh.load_graph(workspace.path()).unwrap();
    assert_eq!(
        graph[0].attrs["answer"],
        AttrValue::String("changed".into())
    );
    std::fs::write(&module, "custom = target_kind()\n").unwrap();
    assert!(resolved.selected_graph(workspace.path()).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn selection_with_unrecordable_observations_is_reloaded_for_execution() {
    let workspace = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let state = external.path().join("state");
    std::fs::write(&state, "before").unwrap();
    std::fs::write(workspace.path().join("module.star"), format!(r#"
def _resolve(ctx):
    host_file_read({state:?} + ".missing", optional = True)
    return {{"attrs": {{"state": host_file_read({state:?})}}}}
def _impl(ctx):
    return {{"state": ctx["attr"]["state"]}}
custom = target_kind(resolver = _resolve, impl = _impl, attrs = [attr("state", "string")], verbs = [verb("build", [])])
"#, state = state.display().to_string())).unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("module.star", "custom")

modules(
    paths = ["module.star"],
)

custom(
    name = "root",
)
"#,
    )
    .unwrap();
    let mut resolved =
        super::super::configuration::resolve(workspace.path(), &ConfigurationOverrides::default())
            .unwrap();
    resolved
        .prepare_build_selection(workspace.path(), SandboxMode::Off)
        .unwrap();
    assert!(!resolved
        .selection
        .as_ref()
        .unwrap()
        .record
        .observations
        .is_complete());
    assert_eq!(
        resolved.load_graph(workspace.path()).unwrap()[0].attrs["state"],
        AttrValue::String("before".into())
    );
    std::fs::write(&state, "after").unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let session = BuildSession::load_workspace_with_configuration(
        workspace.path(),
        &cache,
        SandboxMode::Off,
        &resolved,
        &KnownChanges::Unknown,
    )
    .await
    .unwrap();
    let result = session
        .build_with_analysis(session.target("root").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&result.provider).unwrap(),
        serde_json::json!({"state": "after"})
    );
}

#[tokio::test]
async fn named_dependency_roles_reach_starlark_in_declared_order() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let mut root = target_with_verbs("Root", &["Library"], &[], &["build"], []);
    root.dependency_edges.insert(
        "plugins".to_string(),
        vec!["PluginB".to_string(), "PluginA".to_string()],
    );
    let graph = vec![
        root,
        target_with_verbs("Library", &[], &[], &["build"], []),
        target_with_verbs("PluginA", &[], &[], &["build"], []),
        target_with_verbs("PluginB", &[], &[], &["build"], []),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );

    let outcome = session
        .build_with_analysis(&graph[0])
        .await
        .unwrap()
        .unwrap();

    assert_eq!(
        outcome.provider["default_deps"],
        serde_json::json!(["Library"])
    );
    assert_eq!(
        outcome.provider["plugin_deps"],
        serde_json::json!(["PluginB", "PluginA"])
    );
}

#[cfg(unix)]
#[tokio::test]
async fn verb_runs_are_salted_by_dependency_action_digests() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("dep.txt"), b"one").unwrap();
    let cache = CacheProvider::open_local(workspace.path().join(".struo/cache"));
    let graph = vec![
        target_with_verbs("Dep", &[], &["dep.txt"], &["build"], []),
        target_with_verbs(
            "Root",
            &["Dep"],
            &[],
            &["test"],
            [("read_dependency_output".to_string(), AttrValue::Bool(true))],
        ),
    ];
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();

    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );
    let first = session
        .run_with_analysis(&graph[1], "test")
        .await
        .unwrap()
        .unwrap();

    std::fs::write(workspace.path().join("dep.txt"), b"two").unwrap();
    let analyzer = AnalysisEngine::from_source(GRAPH_TEST_PRELUDE).unwrap();
    let session = BuildSession::new_with_analyzer(
        workspace.path(),
        &cache,
        graph.clone(),
        analyzer,
        SandboxMode::default(),
    );
    let second = session
        .run_with_analysis(&graph[1], "test")
        .await
        .unwrap()
        .unwrap();

    assert_ne!(first.action_digest, second.action_digest);
}

#[tokio::test]
async fn a_reused_outcome_needs_its_absent_intermediate_outputs_in_the_local_cache() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
    let snapshot = ".struo/out/image/instructions/2/image";
    let digest = Digest::of_bytes(b"snapshot");
    let outcome = BuildOutcome {
        workspace_local: false,
        provider: serde_json::json!({}).into(),
        action_digest: Digest::of_bytes(b"action"),
        input_digest: None,
        input_fingerprint: None,
        source_digests: None,
        available_inputs: BTreeMap::new(),
        outputs: Vec::new(),
        cache_tag: "hit",
        cache_state: struo_core::EvidenceCacheState::Hit,
        result: ActionResult {
            exit_code: 0,
            stdout: None,
            stderr: None,
            outputs: BTreeMap::from([(snapshot.to_string(), digest)]),
        },
        cached_results: Vec::new(),
        intermediate_outputs: BTreeSet::from([snapshot.to_string()]),
        read_only_outputs: BTreeSet::new(),
        per_action_outcomes: Vec::new(),
        tracked_reads: None,
        cache_keys: Vec::new(),
        input_layer: None,
    };

    assert!(
        !intermediate_outputs_cached(
            &outcome.intermediate_outputs,
            &outcome.result,
            workspace.path(),
            &cache
        )
        .await
    );
    assert_eq!(cache.put_blob(b"snapshot").await.unwrap(), digest);
    assert!(
        intermediate_outputs_cached(
            &outcome.intermediate_outputs,
            &outcome.result,
            workspace.path(),
            &cache
        )
        .await
    );
}

#[tokio::test]
async fn raw_graph_convenience_does_not_authorize_source_guards_handoff_or_replay() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        "load('defs.star', 'guarded')\nguarded(name = 'probe')\n",
    )
    .unwrap();
    std::fs::write(workspace.path().join("defs.star"), "def _resolve(ctx):\n    return {\"attrs\": {\"guard\": \"known\" if ctx[\"configuration_preimages\"] != None else \"unknown\"}}\nguarded = target_kind(attrs = [attr(\"guard\", \"string\")], resolver = _resolve)\n").unwrap();
    let cache = CacheProvider::Local(struo_cas::Cas::open(workspace.path().join("cas")));
    let mut resolved =
        super::super::configuration::resolve(workspace.path(), &ConfigurationOverrides::default())
            .unwrap();
    let (mut graph, loading) = resolved.load_graph_recorded(workspace.path()).unwrap();
    resolved.loading = loading;
    graph[0].deferred = Some(Arc::new(serde_json::from_value(serde_json::json!({
        "owner": graph[0].label,
        "request": {"key": "pending", "after": [], "implementation": "expand_fixture", "promises": {"probe": "guarded"}}
    })).unwrap()));
    let raw = BuildSession::new_with_options(
        workspace.path(),
        &cache,
        graph.clone(),
        AnalysisOptions::default(),
        SandboxMode::default(),
    )
    .await
    .unwrap();
    assert!(raw.loading.is_none());
    assert!(raw.replay.is_none());
    let (seeds, _) = resolved
        .workspace_targets_recorded(workspace.path())
        .unwrap();
    let (unknown, record) = raw
        .analyzer
        .load_graph_workspace_from_targets_recorded(workspace.path(), seeds)
        .unwrap();
    assert!(record.loading.is_none());
    assert_eq!(
        unknown[0].attrs["guard"],
        AttrValue::String("unknown".into())
    );
    let known = raw.analyzer.load_graph_workspace(workspace.path()).unwrap();
    assert_eq!(known[0].attrs["guard"], AttrValue::String("known".into()));
    raw.analyzer
        .analyze_target(&graph[0], workspace.path(), &[])
        .unwrap();
    let error = raw.discovery_handoff().unwrap_err();
    assert!(
        error
            .chain()
            .any(|cause| cause.to_string() == "missing invocation loading evidence"),
        "{error:#}"
    );
    let paired = BuildSession::new_with_options_with_configuration(
        workspace.path(),
        &cache,
        graph,
        AnalysisOptions::default(),
        SandboxMode::default(),
        &resolved,
    )
    .await
    .unwrap();
    assert!(paired.loading.is_some());
    assert!(paired.replay.is_some());
    assert!(paired.discovery_handoff().is_ok());
}
