use super::*;

fn eval(source: &str) -> Result<String, String> {
    eval_prelude_source_to_repr(format!("{}\n{source}", all_prelude_source()))
}

/// The targets a workspace of `files` gets, as JSON.
fn resolve(files: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let files = files.iter().copied().collect::<BTreeMap<&str, &str>>();
    let resolved = eval(&format!(
        r#"result = _json_encode(blood_workspace["resolver"]({{"label": {{"id": "blood", "name": "blood", "package": ""}}, "files": {}, "attr": {{}}}}))"#,
        serde_json::to_string(&files).unwrap()
    ))?;
    Ok(serde_json::from_str(&resolved).unwrap())
}

fn target<'a>(graph: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    graph["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["name"] == name)
        .unwrap_or_else(|| panic!("no target `{name}` in {graph:#}"))
}

const WORKSPACE: &str = r#"
/// Packages of the shop.
Workspace {
    members: ["apps/*", "lib/**"]
    grants: [Grant { via: ["http", "tls"], caps: [.Net] }]
    toolchain: "0.0.22"
}
"#;
const SHOP: &str = r#"Package {
    name: "shop", entry: "shop.main"
    deps: [
        Dep { name: "cart" }
        Dep { name: "std" }
    ]
    test_deps: [Dep { name: "fakes", source: blood.DepSource.Path { path: "../../lib/fakes" } }]
}"#;

#[test]
fn a_program_is_built_from_its_dependencies_only() {
    let graph = resolve(&[
        ("workspace.blood", WORKSPACE),
        ("apps/shop/package.blood", SHOP),
        ("apps/admin/package.blood", r#"Package { name: "admin" }"#),
        ("lib/cart/package.blood", r#"Package { name: "cart" }"#),
        ("lib/cart/deep/package.blood", r#"Package { name: "deep" }"#),
        ("lib/fakes/package.blood", r#"Package { name: "fakes" }"#),
        // No member: `apps/*` matches one level.
        ("apps/shop/old/package.blood", r#"Package { name: "old" }"#),
    ])
    .unwrap();
    let shop = target(&graph, "shop");
    assert_eq!(shop["kind"], "blood_binary");
    assert_eq!(
        shop["srcs"],
        serde_json::json!(["apps/shop/**/*.blood", "lib/cart/**/*.blood"])
    );
    assert_eq!(
        target(&graph, "shop.check")["dependencies"]["checks"],
        serde_json::json!(["./cart.check"])
    );
    let excluded = shop["attrs"]["srcs_exclude"].to_string();
    for path in [
        "apps/shop/old/**",
        "lib/cart/deep/**",
        "apps/shop/**/*_tests.blood",
    ] {
        assert!(excluded.contains(path), "{path} is not in {excluded}");
    }
    let workspace = shop["attrs"]["_workspace"].as_str().unwrap();
    assert!(
        workspace.contains(r#"members: ["apps/shop", "lib/cart"]"#),
        "{workspace}"
    );
    // A grant for a package the program does not use makes Blood stop.
    assert!(workspace.contains("grants: []"), "{workspace}");

    let test = target(&graph, "shop.test");
    assert_eq!(
        test["srcs"],
        serde_json::json!([
            "apps/shop/**/*",
            "lib/cart/**/*.blood",
            "lib/fakes/**/*.blood"
        ])
    );
    let names = graph["targets"].to_string();
    assert!(!names.contains(r#""old""#), "{names}");
}

#[test]
fn external_packages_keep_their_lock_and_grants() {
    let app = r#"Package { name: "app", entry: "app.main", deps: [Dep { name: "http", source: .Blood }] }"#;
    let error = resolve(&[
        (
            "workspace.blood",
            r#"Workspace { members: ["app"], toolchain: "0.0.22" }"#,
        ),
        ("app/package.blood", app),
    ])
    .unwrap_err();
    assert!(error.contains("blood pkg lock"), "{error}");

    let graph = resolve(&[
        ("workspace.blood", r#"Workspace { members: ["app"], toolchain: "0.0.22" }"#),
        ("package.lock", "Lock { deps: [] }"),
        ("app/package.blood", app),
        // The root package is no member, but Blood still reads its grants.
        ("package.blood", r#"Package { name: "root", grants: [Grant { via: ["http", "tls"], caps: [.Net] }, Grant { via: ["pg", "tls"], allow_ffi: true }] }"#),
    ])
    .unwrap();
    let app = target(&graph, "app");
    assert_eq!(
        app["deps"],
        serde_json::json!(["./blood.toolchain", "./blood.packages"])
    );
    assert!(app["srcs"].to_string().contains("package.lock"));
    let workspace = app["attrs"]["_workspace"].as_str().unwrap();
    assert!(
        workspace.contains(r#"grants: [Grant { via: ["http", "tls"], caps: [.Net] }]"#),
        "{workspace}"
    );
}

#[test]
fn a_program_called_like_its_workspace_gets_another_name() {
    let graph = resolve(&[(
        "package.blood",
        r#"Package { name: "blood", entry: "blood.main", toolchain: "0.0.22" }"#,
    )])
    .unwrap();
    assert_eq!(target(&graph, "blood.program")["kind"], "blood_binary");
    assert_eq!(
        target(&graph, "blood.toolchain")["attrs"]["version"],
        "0.0.22"
    );
}

#[test]
fn an_unknown_dependency_names_similar_packages() {
    let error = resolve(&[
        ("workspace.blood", WORKSPACE),
        (
            "apps/shop/package.blood",
            r#"Package { name: "shop", deps: [Dep { name: "carts" }] }"#,
        ),
        ("lib/cart/package.blood", r#"Package { name: "cart" }"#),
    ])
    .unwrap_err();
    assert!(error.contains("depends on `carts`"), "{error}");
    assert!(error.contains("similar name: cart"), "{error}");
}

#[test]
fn a_manifest_struo_cannot_read_stops_the_build() {
    for (source, problem) in [
        (r#"Package { name: "a" "#, "expected one complete"),
        (r#"Package { name: "a", name: "b" }"#, "set twice"),
        (r#"Package { name: "a }"#, "not closed"),
        (r#"Package { name: "${x}" }"#, "cannot hold `$`"),
        (
            "Workspace { members: [] }",
            "expected one complete `Package",
        ),
        (
            r#"Package { name: "a", deps: [Dep { name: "b", source: .Ftp }] }"#,
            "source of `b`",
        ),
    ] {
        let error = resolve(&[("package.blood", source)]).unwrap_err();
        assert!(error.contains(problem), "{source}: {error}");
    }
}

/// Plans the steps after the compiler wrote `manifest`.
fn plan(manifest: &str, target: &str, os: &str) -> (AnalysisStore, Result<String, String>) {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("ir")).unwrap();
    std::fs::write(workspace.path().join("ir/MANIFEST.txt"), manifest).unwrap();
    let source = format!(
        r#"blood_link_plan({{
    "label": {{"id": "app"}},
    "build_dir": ".struo/out/app",
    "inputs": ["ir/MANIFEST.txt"],
    "outputs": [".struo/out/app/bin/app"],
    "args": {{"name": "app", "ir": "ir", "target": {target:?}, "os": {os:?}, "clang": {{"path": "/usr/bin/clang", "identity": "clang 18"}}, "members": [{{"dir": "", "name": "app", "link": {{"common": {{"libs": ["z"], "lib_dirs": ["native"]}}, "macos": {{"frameworks": ["Metal"]}}}}}}], "external": [], "stage": "stage", "packages": ""}},
}})
result = "planned""#
    );
    with_active_store(store_for(workspace.path(), "app"), || eval(&source))
}

const LINUX: &str = "x86_64-unknown-linux-gnu";

fn ir_manifest(shards: &str) -> String {
    format!("schema: b2.seed.ir.v1\nentry: app.main\ntarget: {LINUX}\ncflags: -O3 --target={LINUX}\n{shards}")
}

#[test]
fn a_new_ir_file_keeps_the_results_of_the_others() {
    let compiles = |shards: &str| {
        let (store, result) = plan(&ir_manifest(shards), LINUX, "linux");
        assert_eq!(result.unwrap(), "planned");
        store
            .actions
            .into_iter()
            .filter(|action| action.argv.iter().any(|arg| arg == "-c"))
            .map(|action| (action.argv, action.inputs, action.outputs))
            .collect::<Vec<_>>()
    };
    let before = compiles("0000-const.ll 10 aa\n0001-shard_1.ll 30 bb\n");
    let after = compiles("0000-const.ll 10 aa\n0001-shard_0.ll 20 cc\n0002-shard_1.ll 30 bb\n");
    assert_eq!((before.len(), after.len()), (2, 3));
    for compile in before {
        assert!(after.contains(&compile), "{compile:?} is not in {after:?}");
    }
}

#[test]
fn the_link_uses_what_the_manifests_ask_for_on_this_system() {
    let (store, result) = plan(&ir_manifest("0000-entry.ll 10 aa\n"), LINUX, "linux");
    assert_eq!(result.unwrap(), "planned");
    let link = action_by_identifier(&store, "app:link");
    for flag in ["-Lstage/native", "-lz"] {
        assert!(link.argv.iter().any(|arg| arg == flag), "{:?}", link.argv);
    }
    assert!(!link.argv.iter().any(|arg| arg == "-framework"));
    assert!(link.inputs.contains(&"stage/native".to_string()));
}

#[test]
fn ir_for_another_platform_or_in_another_format_is_refused() {
    let manifest = ir_manifest("0000-entry.ll 10 aa\n");
    let (_, result) = plan(&manifest, "aarch64-unknown-linux-gnu", "linux");
    let error = result.unwrap_err();
    assert!(
        error.contains("instead of `aarch64-unknown-linux-gnu`"),
        "{error}"
    );
    let (_, result) = plan(&manifest.replace("ir.v1", "ir.v2"), LINUX, "linux");
    let error = result.unwrap_err();
    assert!(error.contains("b2.seed.ir.v2"), "{error}");
}
