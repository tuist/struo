use super::prelude_schemas::parse_target_kind_schemas;
use super::*;
use crate::error::Error;
use crate::target::Target;

fn source_with_common(source: &str) -> String {
    format!("{}\n{source}", crate::modules::common_module_source())
}

#[test]
fn parse_target_kind_schemas_rejects_invalid_syntax() {
    let err = parse_target_kind_schemas("test.star", "demo_kind = target_kind(").unwrap_err();
    assert!(matches!(err, Error::Eval { .. }));
}

#[test]
fn parse_target_kind_schemas_requires_target_kind_exports() {
    let err = parse_target_kind_schemas("test.star", "OTHER = []").unwrap_err();
    match err {
        Error::Eval { message, .. } => {
            assert!(message.contains("no target kind symbols exported"));
        }
        other => panic!("expected Error::Eval, got {other:?}"),
    }
}

#[test]
fn parse_target_kind_schemas_rejects_invalid_kind_type() {
    let source = source_with_common(r#"demo_kind = target_kind(kind = 7, docs = "Demo kind")"#);
    let err = parse_target_kind_schemas("test.star", &source).unwrap_err();
    match err {
        Error::Eval { message, .. } => {
            assert!(message.contains("kind should be a string or None"));
        }
        other => panic!("expected Error::Eval, got {other:?}"),
    }
}

#[test]
fn parse_target_kind_schemas_reports_missing_target_kind_field() {
    let err = parse_target_kind_schemas("test.star", r#"demo_kind = {"_struo_target_kind": True}"#)
        .unwrap_err();
    match err {
        Error::Eval { message, .. } => assert!(message.contains("is missing")),
        other => panic!("expected Error::Eval, got {other:?}"),
    }
}

#[test]
fn parse_target_kind_schemas_accepts_minimal_valid_target_kind() {
    let source = source_with_common(r#"demo = target_kind(docs = "Demo kind")"#);
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();
    assert_eq!(schemas.len(), 1);
    assert_eq!(schemas[0].kind, "demo");
}

#[test]
fn parse_target_kind_schemas_exposes_tool_requirements() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
tools = [tool("rust", executables = ["rustc", "cargo"])],
)"#,
    );
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(
        schemas[0].tools,
        vec![ToolRequirement {
            name: "rust".to_string(),
            executables: vec!["rustc".to_string(), "cargo".to_string()],
            expose: Vec::new(),
        }]
    );
}

#[test]
fn parse_target_kind_schemas_exposes_allowed_attribute_values() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
attrs = [
    attr("mode", "string", allowed_values = ["fast", "small"]),
],
)"#,
    );
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(
        schemas[0].attrs[0].allowed_values,
        vec!["fast".to_string(), "small".to_string()]
    );
}

#[test]
fn parse_target_kind_schemas_exposes_disallowed_attribute_values() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
attrs = [
    attr("mode", "string", disallowed_values = ["", "all"]),
],
)"#,
    );
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(
        schemas[0].attrs[0].disallowed_values,
        vec![String::new(), "all".to_string()]
    );
}

#[test]
fn parse_target_kind_schemas_rejects_allowed_values_on_non_string_attributes() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
attrs = [
    attr("count", "int", allowed_values = ["1", "2"]),
],
)"#,
    );

    let error = parse_target_kind_schemas("test.star", &source).unwrap_err();

    assert!(error
        .to_string()
        .contains("supported only for string and target attributes"));
}

#[test]
fn parse_target_kind_schemas_rejects_disallowed_values_on_non_string_attributes() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
attrs = [
    attr("count", "int", disallowed_values = ["0"]),
],
)"#,
    );

    let error = parse_target_kind_schemas("test.star", &source).unwrap_err();

    assert!(error
        .to_string()
        .contains("supported only for string and target attributes"));
}

#[test]
fn parse_target_kind_schemas_exposes_dependency_count_bounds() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
deps = [
    dep("deps", ["provider"], min_count = 1, max_count = 1),
],
)"#,
    );
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(schemas[0].deps[0].min_count, 1);
    assert_eq!(schemas[0].deps[0].max_count, Some(1));
}

#[test]
fn parse_target_kind_schemas_rejects_invalid_dependency_count_bounds() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
deps = [
    dep("deps", ["provider"], min_count = 2, max_count = 1),
],
)"#,
    );

    let error = parse_target_kind_schemas("test.star", &source).unwrap_err();

    assert!(error.to_string().contains("min_count must not exceed"));
}

#[test]
fn parse_target_kind_schemas_exposes_source_references() {
    let source = source_with_common(
        r#"demo = target_kind(
docs = "Demo kind",
source_references = [
    source_reference(
        "Example Build",
        "example_library",
        "https://example.com/example_library",
        "Use when adopting an existing example_library target.",
        content_digest = "0123456789abcdef",
    ),
],
)"#,
    );
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(
        schemas[0].source_references,
        vec![SourceReference {
            system: "Example Build".to_string(),
            symbol: "example_library".to_string(),
            url: "https://example.com/example_library".to_string(),
            use_when: "Use when adopting an existing example_library target.".to_string(),
            content_digest: Some("0123456789abcdef".to_string()),
        }]
    );
}

#[test]
fn parse_target_kind_schemas_accepts_legacy_rule_alias() {
    let source = source_with_common(r#"demo = rule(docs = "Demo kind")"#);
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();
    assert_eq!(schemas.len(), 1);
    assert_eq!(schemas[0].kind, "demo");
}

#[test]
fn workspace_module_paths_extend_graph_schemas() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("modules")).unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"load("modules/demo.star", "demo_kind")

modules(
    paths = ["modules/*.star"],
)

demo_kind(
    name = "Hello",
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/demo.star"),
        r#"
demo_kind = target_kind(
docs = "Demo kind",
attrs = [],
deps = [],
providers = ["demo_provider"],
verbs = [
    verb("build", ["default"]),
],
)
"#,
    )
    .unwrap();

    let graph = load_graph_workspace(tmp.path()).unwrap();

    assert_eq!(graph.len(), 1);
    assert_eq!(graph[0].kind, "demo_kind");
    assert_eq!(graph[0].providers, vec!["demo_provider"]);
    assert_eq!(graph[0].verbs[0].name, "build");
    assert!(graph[0].diagnostics.is_empty());
}

#[test]
fn workspace_target_kind_examples_resolve_relative_to_module_file() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("modules/examples/demo/src")).unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        "modules(paths = [\"modules/*.star\"])\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/demo.star"),
        r#"
demo_kind = target_kind(
docs = "Demo kind",
examples = [
    example(
        "minimal",
        name = "Minimal demo",
        use_when = "Start a minimal demo target.",
        path = "examples/demo",
    ),
],
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/examples/demo/struo.star"),
        "load(\"../../demo.star\", \"demo_kind\")\ndemo_kind(name = \"Demo\")\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/examples/demo/src/main.txt"),
        "hello\n",
    )
    .unwrap();

    let schema = target_kind_schemas_for_workspace(tmp.path())
        .unwrap()
        .into_iter()
        .find(|schema| schema.kind == "demo_kind")
        .unwrap();
    assert_eq!(schema.examples[0].slug, "minimal");

    let bundle = crate::examples::load_target_kind_example(&schema, "minimal").unwrap();

    assert_eq!(bundle.name, "Minimal demo");
    assert!(bundle.files.iter().any(|file| file.path == "struo.star"));
    assert!(bundle.files.iter().any(|file| file.path == "src/main.txt"));
}

#[test]
fn workspace_target_kind_examples_reject_paths_outside_module_package() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("modules")).unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"modules(
    paths = ["modules/*.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/demo.star"),
        r#"
demo_kind = target_kind(
docs = "Demo kind",
examples = [
    example(
        "bad",
        name = "Bad demo",
        use_when = "This should fail.",
        path = "../examples/bad",
    ),
],
)
"#,
    )
    .unwrap();

    let err = target_kind_schemas_for_workspace(tmp.path()).unwrap_err();

    assert!(err
        .to_string()
        .contains("must stay inside the module package"));
}

#[test]
fn workspace_module_paths_reject_duplicate_kinds() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("modules")).unwrap();
    std::fs::write(
        tmp.path().join("struo.star"),
        r#"modules(
    paths = ["modules/*.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/demo.star"),
        r#"
demo_kind = target_kind(
docs = "Duplicate",
attrs = [],
deps = [],
providers = [],
verbs = [],
)
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("modules/other.star"),
        r#"
demo_kind = target_kind(
docs = "Duplicate",
attrs = [],
deps = [],
providers = [],
verbs = [],
)
"#,
    )
    .unwrap();

    let err = target_kind_schemas_for_workspace(tmp.path()).unwrap_err();

    assert!(err.to_string().contains("declared more than once"));

    std::fs::write(
        tmp.path().join("modules/other.star"),
        "c_library = target_kind(docs = \"Shadowing a built-in kind\")\n",
    )
    .unwrap();
    let err = target_kind_schemas_for_workspace(tmp.path()).unwrap_err();
    assert!(err
        .to_string()
        .contains("target kind `c_library` is declared more than once"));
}

#[test]
fn unknown_kind_gets_diagnostic_and_no_verbs() {
    let target = Target {
        package: "pkg".to_string(),
        kind: "mystery_kind".to_string(),
        name: "Thing".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };

    let graph = graph_from_targets(&[target]);
    let thing = &graph[0];
    assert!(thing.verbs.is_empty());
    assert!(thing.providers.is_empty());
    assert_eq!(thing.diagnostics.len(), 1);
    assert_eq!(thing.diagnostics[0].code, "unknown_target_kind");
    assert!(thing.diagnostics[0]
        .message
        .contains("`mystery_kind` has no target kind schema"));
}

#[test]
fn graph_attrs_fall_back_to_string_attrs_when_untyped() {
    let mut attrs = BTreeMap::new();
    attrs.insert("mode".to_string(), "debug".to_string());
    let target = Target {
        package: "pkg".to_string(),
        kind: "script".to_string(),
        name: "Tool".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs,
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };

    let graph = graph_from_targets(&[target]);
    assert_eq!(
        graph[0].attrs.get("mode"),
        Some(&AttrValue::String("debug".to_string()))
    );
}

#[test]
fn script_runtime_becomes_a_graph_tool_requirement() {
    let target = Target {
        package: "tools".to_string(),
        kind: "script_file".to_string(),
        name: "Generate".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::from([("runtime".to_string(), "python".to_string())]),
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };

    let graph = graph_from_targets(&[target]);

    assert_eq!(
        graph[0].tools,
        vec![ToolRequirement {
            name: "python".to_string(),
            executables: vec!["python".to_string()],
            expose: Vec::new(),
        }]
    );
}

#[test]
fn graph_from_targets_attaches_built_in_schema_to_each_target() {
    let targets = ["ToolA", "ToolB"].map(|name| Target {
        package: "tools".to_string(),
        kind: "script".to_string(),
        name: name.to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::new(),
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    });

    let graph = graph_from_targets(&targets);

    assert_eq!(graph.len(), 2);
    for target in graph {
        assert!(target.diagnostics.is_empty());
        assert_eq!(target.providers, vec!["files", "script_action"]);
        assert!(target.verbs.iter().any(|verb| verb.name == "build"));
    }
}

#[test]
fn typed_attrs_take_precedence_over_string_attrs() {
    let mut attrs = BTreeMap::new();
    attrs.insert("enabled".to_string(), "false".to_string());
    let mut typed_attrs = BTreeMap::new();
    typed_attrs.insert("enabled".to_string(), AttrValue::Bool(true));
    let target = Target {
        package: "pkg".to_string(),
        kind: "script".to_string(),
        name: "Tool".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs,
        typed_attrs,
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };

    let graph = graph_from_targets(&[target]);
    assert_eq!(graph[0].attrs.get("enabled"), Some(&AttrValue::Bool(true)));
}

#[test]
fn select_on_non_configurable_attribute_emits_a_diagnostic() {
    let mut typed_attrs = BTreeMap::new();
    let mut select_outer = BTreeMap::new();
    let mut branches = BTreeMap::new();
    branches.insert(
        "default".to_string(),
        AttrValue::String("Default".to_string()),
    );
    select_outer.insert("select".to_string(), AttrValue::Map(branches));
    typed_attrs.insert("fixed_name".to_string(), AttrValue::Map(select_outer));
    let target = Target {
        package: "pkg".to_string(),
        kind: "demo_kind".to_string(),
        name: "Thing".to_string(),
        deps: Vec::new(),
        dependency_edges: BTreeMap::new(),
        srcs: Vec::new(),
        visibility: Vec::new(),
        unmet_compatibility: Vec::new(),
        exec_properties: std::collections::BTreeMap::new(),
        attrs: BTreeMap::new(),
        typed_attrs,
        resolver_input_exclude: Vec::new(),
        generated_by: None,
    };
    let schemas = vec![TargetKindSchema {
        kind: "demo_kind".to_string(),
        docs: "Demo kind".to_string(),
        has_resolver: false,
        resolver_metadata_only: false,
        lock: None,
        lock_per_target: false,
        lock_name_fold: None,
        has_impl: false,
        accepts_ready_dependencies: false,
        attrs: vec![attr(
            "fixed_name",
            "string",
            false,
            None,
            "Fixed target name",
            false,
        )],
        deps: Vec::new(),
        providers: Vec::new(),
        verbs: Vec::new(),
        tools: Vec::new(),
        source_references: Vec::new(),
        examples: Vec::new(),
    }];

    let graph = graph_from_targets_with_schemas(&[target], &schemas);
    let diag = graph[0]
        .diagnostics
        .iter()
        .find(|d| d.code == "select_on_non_configurable_attr")
        .expect("expected select_on_non_configurable_attr diagnostic");
    assert!(diag.message.contains("fixed_name"), "{}", diag.message);
}

#[test]
fn built_in_discovery_matches_whole_module_evaluation() {
    let workspace_source = r#"
def _custom_docs():
    return _later_docs()

def _later_docs():
    return c_library["docs"]

custom_kind = target_kind(docs = _custom_docs())
custom_native = native_project(target_kind = "custom_kind", docs = _custom_docs(), markers = ["project.custom"])
"#;
    for suffix in ["", workspace_source] {
        let source = format!("{}{suffix}", crate::modules::built_in_module_source());
        let chunked = super::prelude_schemas::evaluate_prelude_exports(&source);
        // A leading newline selects the unsplit path without changing the program.
        let whole = super::prelude_schemas::evaluate_prelude_exports(&format!("\n{source}"));
        assert_eq!(chunked.target_kinds.unwrap(), whole.target_kinds.unwrap());
        assert_eq!(
            chunked.native_projects.unwrap(),
            whole.native_projects.unwrap()
        );
    }
}

#[test]
fn built_in_schema_contains_expected_core_target_kinds() {
    let kinds = built_in_target_kind_schemas()
        .into_iter()
        .map(|schema| schema.kind)
        .collect::<Vec<_>>();
    assert!(kinds.contains(&"script".to_string()));
    assert!(kinds.len() > 1);
    let unique = kinds.iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unique.len(), kinds.len());
}

#[test]
fn rust_schema_declares_its_mise_tool() {
    let schema = built_in_target_kind_schema("rust_binary").unwrap();

    assert_eq!(schema.tools[0].name, "rust");
    assert_eq!(schema.tools[0].executables, ["rustc"]);
    assert_eq!(schema.tools[0].expose, ["bin", "lib"]);
}

#[test]
fn parse_target_kind_schemas_derives_kind_from_exported_symbol() {
    let source = source_with_common(r#"custom_library = target_kind(docs = "Custom library")"#);
    let schemas = parse_target_kind_schemas("test.star", &source).unwrap();

    assert_eq!(schemas[0].kind, "custom_library");
}

#[test]
fn incompatibility_reaches_every_dependent_and_names_the_chain() {
    let target = |id: &str, deps: &[&str], unmet: &[&str]| -> GraphTarget {
        let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": id, "id": id},
            "kind": "fixture",
            "verbs": [],
        }))
        .unwrap();
        target.deps = deps.iter().map(|dep| (*dep).to_owned()).collect();
        target.unmet_compatibility = unmet.iter().map(|token| (*token).to_owned()).collect();
        target
    };
    let graph = [
        target("app", &["lib"], &[]),
        target("lib", &["epoll"], &[]),
        target("epoll", &[], &["macos"]),
        target("other", &["missing"], &[]),
        target("cycle_a", &["cycle_b"], &[]),
        target("cycle_b", &["cycle_a"], &[]),
    ];
    let incompatible = incompatible_targets(&graph);
    assert_eq!(
        incompatible.keys().collect::<Vec<_>>(),
        ["app", "epoll", "lib"]
    );
    assert_eq!(incompatible["epoll"].unmet, ["macos"]);
    assert_eq!(incompatible["app"].unmet, ["macos"]);
    assert_eq!(incompatible["app"].through, ["lib", "epoll"]);
    assert_eq!(
        incompatible["app"].reason(),
        "depends on incompatible `epoll`, whose target_compatible_with needs inactive `macos`"
    );
    assert_eq!(
        incompatible["epoll"].reason(),
        "target_compatible_with needs inactive `macos`"
    );
}

#[test]
fn incompatible_targets_handles_shared_definition_deps_and_cycles() {
    let make = |id: &str, deps: &[&str], def_deps: Arc<Vec<Arc<String>>>, unmet: &[&str]| {
        let mut target: GraphTarget = serde_json::from_value(serde_json::json!({
            "label": {"package": "", "name": id, "id": id},
            "kind": "fixture",
            "verbs": [],
        }))
        .unwrap();
        target.deps = deps.iter().map(|dep| (*dep).to_owned()).collect();
        target.definition_deps = def_deps;
        target.unmet_compatibility = unmet.iter().map(|token| (*token).to_owned()).collect();
        target
    };
    let shared_ok = Arc::new(vec![Arc::new("ok_dep".to_string())]);
    let shared_bad = Arc::new(vec![
        Arc::new("ok_dep".to_string()),
        Arc::new("bad_dep".to_string()),
    ]);
    // Cycle where `cyc_a` shares `definition_deps` pointing back to `cyc_a`,
    // followed by `bad_dep`; `cyc_b` shares the same slice and must still see `bad_dep`.
    let cyclic_shared = Arc::new(vec![
        Arc::new("cyc_a".to_string()),
        Arc::new("bad_dep".to_string()),
    ]);
    let graph = [
        make("ok_dep", &[], Arc::default(), &[]),
        make("bad_dep", &[], Arc::default(), &["linux"]),
        make("good_1", &[], Arc::clone(&shared_ok), &[]),
        make("good_2", &[], Arc::clone(&shared_ok), &[]),
        make("consumer_1", &[], Arc::clone(&shared_bad), &[]),
        make("consumer_2", &[], Arc::clone(&shared_bad), &[]),
        make("cyc_a", &[], Arc::clone(&cyclic_shared), &[]),
        make("cyc_b", &[], Arc::clone(&cyclic_shared), &[]),
    ];
    let incompatible = incompatible_targets(&graph);
    assert_eq!(
        incompatible.keys().collect::<Vec<_>>(),
        ["bad_dep", "consumer_1", "consumer_2", "cyc_a", "cyc_b"]
    );
    assert_eq!(incompatible["consumer_1"].through, ["bad_dep"]);
    assert_eq!(incompatible["consumer_2"].through, ["bad_dep"]);
    assert_eq!(incompatible["cyc_a"].through, ["bad_dep"]);
    // `cyc_a` is already settled before `cyc_b`, so `cyc_b` must inherit via
    // `cyc_a` rather than reusing `cyc_a`'s cycle-skipped slice result.
    assert_eq!(incompatible["cyc_b"].through, ["cyc_a", "bad_dep"]);
}

fn attr(
    name: &str,
    ty: &str,
    required: bool,
    default: Option<&str>,
    docs: &str,
    configurable: bool,
) -> AttrSchema {
    AttrSchema {
        name: name.to_string(),
        ty: ty.to_string(),
        required,
        required_unless: None,
        default: default.map(str::to_string),
        docs: docs.to_string(),
        configurable,
        implemented: true,
        allowed_values: Vec::new(),
        disallowed_values: Vec::new(),
        enables_verb: None,
        enables_provider: None,
    }
}
