use std::fs;

use serde_json::json;
use tempfile::TempDir;

fn write_seed(workspace: &TempDir, graph: &serde_json::Value) {
    fs::write(
        workspace.path().join("struo.star"),
        r#"turbo_workspace(
    name = "turbo",
    graph_file = "graph.json",
)
"#,
    )
    .unwrap();
    fs::write(workspace.path().join("graph.json"), graph.to_string()).unwrap();
}

fn task(id: &str, directory: &str, command: &str, dependencies: &[&str]) -> serde_json::Value {
    let (package, name) = id.rsplit_once('#').unwrap();
    json!({
        "taskId": id, "package": package, "task": name, "directory": directory,
        "command": command, "dependencies": dependencies,
        "resolvedTaskDefinition": {"outputs": [], "cache": true, "persistent": false},
        "environmentVariables": {"specified": {"env": [], "passThroughEnv": null}, "configured": [], "inferred": [], "passthrough": null},
    })
}

fn owned_workspace() -> TempDir {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"root", "packageManager":"pnpm@10.34.9", "scripts":{"lint":"echo root", "build":"turbo build"}}).to_string(),
    ).unwrap();
    fs::write(root.join("pnpm-workspace.yaml"), "packages:\n  - 'packages/{app,bridge,base,external,excluded}'\n  - '!packages/excluded'\nlinkWorkspacePackages: true\n").unwrap();
    for (name, manifest) in [
        (
            "app",
            json!({"name":"app", "scripts":{"build":"echo app", "test":"echo test", "lint":"echo lint", "unconfigured":"echo never"}, "dependencies":{"bridge":"workspace:*", "external":"^9.0.0"}}),
        ),
        (
            "bridge",
            json!({"name":"bridge", "dependencies":{"alias":"workspace:base@*"}}),
        ),
        (
            "base",
            json!({"name":"base", "version":"1.2.3", "scripts":{"build":"echo base", "prebuild":"echo pre", "lint":"echo lint"}}),
        ),
        (
            "external",
            json!({"name":"external", "version":"1.0.0", "scripts":{"build":"echo external", "test":"echo external-test"}}),
        ),
        (
            "excluded",
            json!({"name":"excluded", "scripts":{"build":"echo excluded"}}),
        ),
    ] {
        let directory = root.join("packages").join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("package.json"), manifest.to_string()).unwrap();
    }
    fs::write(root.join("global.txt"), "global").unwrap();
    fs::write(root.join("turbo.jsonc"), r#"{
      // A root task is explicit, not inferred from package scripts.
      "globalDependencies": ["global.txt"],
      "globalEnv": ["TURBO_OWNED_ABSENT"],
      "tasks": {
        "build": {"dependsOn":["^build", "prebuild"], "inputs":["$TURBO_DEFAULT$", ".env*"], "outputs":["dist/**", "!dist/tmp/**"]},
        "prebuild": {"cache":false},
        "test": {"dependsOn":["build"]},
        "lint": {"dependsOn":["^build"]},
        "external#build": {"outputs":["custom/**"]},
        "//#lint": {},
      },
    }"#).unwrap();
    fs::write(root.join("packages/app/turbo.json"), json!({"extends":["//"], "tasks":{"build":{"inputs":["$TURBO_EXTENDS$", "$TURBO_ROOT$/global.txt"], "outputs":[], "env":["APP_MODE"]}}}).to_string()).unwrap();
    workspace
}

fn linking_workspace(manager: &str, enabled: Option<bool>) -> TempDir {
    let workspace = owned_workspace();
    let root = workspace.path();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    manifest["packageManager"] = json!(manager);
    if !manager.starts_with("pnpm") {
        manifest["workspaces"] = json!([
            "packages/app",
            "packages/bridge",
            "packages/base",
            "packages/external"
        ]);
    }
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let mut app: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("packages/app/package.json")).unwrap()).unwrap();
    app["dependencies"] = json!({"bridge":"*", "base":"^1.0.0", "external":"^9.0.0"});
    fs::write(root.join("packages/app/package.json"), app.to_string()).unwrap();
    let config = format!(
        "packages:\n  - 'packages/{{app,bridge,base,external,excluded}}'\n  - '!packages/excluded'\n{}",
        enabled.map_or_default(|value| format!("linkWorkspacePackages: {value}\n"))
    );
    fs::write(root.join("pnpm-workspace.yaml"), config).unwrap();
    workspace
}

fn global_workspace() -> TempDir {
    let workspace = owned_workspace();
    fs::write(workspace.path().join("turbo.jsonc"), json!({
        "futureFlags":{"globalConfiguration":true, "affectedUsingTaskInputs":true},
        "global":{"inputs":["global.txt"], "env":["GLOBAL_FLAG"], "passThroughEnv":["GLOBAL_PASS"]},
        "tasks":{"build":{"dependsOn":["^build"], "inputs":["src/**"], "outputs":["dist/**"], "env":["BASE_ENV"], "cache":false}, "test":{"dependsOn":["build"]}, "//#lint":{}}
    }).to_string()).unwrap();
    fs::write(workspace.path().join("packages/app/turbo.json"), json!({"extends":["//"], "tasks":{"build":{"extends":false, "outputs":["fresh/**"], "env":["APP_ENV"]}}}).to_string()).unwrap();
    workspace
}

fn dependency_protocol_cases() -> Vec<(
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
)> {
    vec![
        ("file_other", "b", "file:../other", Some("b")),
        ("file_missing", "b", "file:../missing", Some("b")),
        ("file_outside", "b", "file:../../../outside", None),
        ("link_other", "b", "link:../other", Some("b")),
        ("link_outside", "b", "link:../../../outside", None),
        ("alias_missing", "b", "workspace:missing@*", None),
        ("alias_mismatch", "b", "workspace:other@*", Some("other")),
        ("alias_renamed", "alias", "workspace:b@*", Some("b")),
        ("version_mismatch", "b", "workspace:^9.0.0", Some("b")),
        ("alias_version", "alias", "workspace:b@^9.0.0", None),
        ("same_name_version", "b", "workspace:b@^9.0.0", Some("b")),
        ("bare_name", "b", "workspace:other", Some("b")),
        ("path_other", "b", "workspace:../other", Some("other")),
        ("path_missing", "b", "workspace:../missing", None),
        ("path_outside", "b", "workspace:../../../outside", None),
        ("path_root", "b", "workspace:packages/other", Some("other")),
        (
            "path_root_normalized",
            "b",
            "workspace:./packages/other",
            Some("other"),
        ),
        (
            "path_precedence",
            "b",
            "workspace:aa/other",
            Some("relative_other"),
        ),
    ]
}

fn dependency_protocol_workspace() -> TempDir {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","packageManager":"npm@11.0.0","workspaces":["packages/*","packages/*/aa/other","aa/other"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("turbo.json"),
        r#"{"tasks":{"build":{"dependsOn":["^build"]}}}"#,
    )
    .unwrap();
    for (name, path) in [
        ("b", "packages/b"),
        ("other", "packages/other"),
        ("root_other", "aa/other"),
        ("relative_other", "packages/path_precedence/aa/other"),
    ] {
        let directory = root.join(path);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("package.json"),
            json!({"name":name, "version":"1.0.0", "scripts":{"build":"echo package"}}).to_string(),
        )
        .unwrap();
    }
    for (case, name, spec, _) in dependency_protocol_cases() {
        let directory = root.join("packages").join(case);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("package.json"),
            json!({"name":case, "scripts":{"build":"echo case"}, "dependencies":{name:spec}})
                .to_string(),
        )
        .unwrap();
    }
    workspace
}

#[test]
fn owned_graph_preserves_native_dependency_protocol_edges() {
    let workspace = dependency_protocol_workspace();
    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    assert!(targets.iter().all(|target| target.diagnostics.is_empty()));
    for (case, name, spec, expected) in dependency_protocol_cases() {
        let target = targets
            .iter()
            .find(|target| target.label.id == format!("{case}__build"))
            .unwrap();
        let expected = expected
            .into_iter()
            .map(|name| format!("{name}__build"))
            .collect::<Vec<_>>();
        assert_eq!(target.deps, expected, "{case}: {name} = {spec}");
    }
}

fn report_dependency_protocol_edges(
    dry: &serde_json::Value,
    owned: &[struo_frontend::GraphTarget],
) {
    for (case, name, spec, _) in dependency_protocol_cases() {
        let native = dry["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["taskId"] == format!("{case}#build"))
            .unwrap();
        let target = owned
            .iter()
            .find(|target| target.label.id == format!("{case}__build"))
            .unwrap();
        eprintln!(
            "{case}: {name}={spec}; native edges {}; owned edges {:?}; owned diagnostics {:?}",
            native["dependencies"], target.deps, target.diagnostics
        );
    }
}

#[test]
fn owned_graph_applies_global_configuration_after_task_inheritance_opt_out() {
    let workspace = global_workspace();
    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let find = |id: &str| targets.iter().find(|target| target.label.id == id).unwrap();
    let attr = |id: &str, name: &str| serde_json::to_value(&find(id).attrs[name]).unwrap();
    assert!(find("app__build").deps.is_empty());
    assert_eq!(attr("app__build", "cache"), json!(true));
    assert_eq!(attr("base__build", "cache"), json!(false));
    assert_eq!(
        attr("app__build", "env_inherit"),
        json!(["GLOBAL_FLAG", "GLOBAL_PASS", "APP_ENV"])
    );
    assert_eq!(
        attr("app__build", "task_inputs"),
        json!(["global.txt", "global.txt/**/*"])
    );
    assert_eq!(
        attr("base__build", "task_inputs"),
        json!(["global.txt", "global.txt/**/*", "packages/base/src/**"])
    );
    assert_eq!(
        attr("app__build", "outputs"),
        json!(["packages/app/fresh/**"])
    );
}

#[test]
fn owned_graph_distinguishes_package_manager_linking_and_range_mismatches() {
    for (manager, enabled, npmrc, linked) in [
        ("pnpm@10.34.9", None, None, false),
        ("pnpm@10.34.9", Some(true), None, true),
        ("pnpm@10.34.9", None, Some("deep"), true),
        ("pnpm@8.15.0", None, None, true),
        ("pnpm@8.15.0", None, Some("false"), false),
        ("npm@11.0.0", None, None, true),
        ("yarn@1.22.22", None, None, true),
        ("bun@1.3.0", None, None, true),
    ] {
        let workspace = linking_workspace(manager, enabled);
        if let Some(value) = npmrc {
            fs::write(
                workspace.path().join(".npmrc"),
                format!("link-workspace-packages={value}\n"),
            )
            .unwrap();
        }
        let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let build = targets
            .iter()
            .find(|target| target.label.id == "app__build")
            .unwrap();
        assert_eq!(
            build.deps,
            if linked { vec!["base__build"] } else { vec![] },
            "{manager} {enabled:?}"
        );
        let sources = serde_json::to_value(&build.attrs["source_dirs"]).unwrap();
        assert_eq!(
            sources,
            if linked {
                json!(["packages/app", "packages/base", "packages/bridge"])
            } else {
                json!(["packages/app"])
            },
            "{manager} {enabled:?}"
        );
    }
}

#[test]
fn owned_graph_preserves_workspace_inheritance_transit_nodes_and_settings() {
    let workspace = owned_workspace();
    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let mut ids = targets
        .iter()
        .map(|target| target.label.id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "app__build",
            "app__lint",
            "app__test",
            "base__build",
            "base__lint",
            "base__prebuild",
            "external__build",
            "external__test",
            "root__lint",
            "turbo"
        ]
    );
    let find = |id: &str| targets.iter().find(|target| target.label.id == id).unwrap();
    let attr = |id: &str, name: &str| serde_json::to_value(&find(id).attrs[name]).unwrap();
    assert_eq!(find("app__build").deps, ["base__build"]);
    assert_eq!(find("app__test").deps, ["app__build"]);
    assert_eq!(find("base__build").deps, ["base__prebuild"]);
    assert!(find("external__build").deps.is_empty());
    assert_eq!(attr("app__build", "outputs"), json!([]));
    assert_eq!(attr("base__prebuild", "cache"), json!(false));
    assert_eq!(
        attr("external__build", "outputs"),
        json!(["packages/external/custom/**"])
    );
    assert_eq!(
        attr("app__build", "source_dirs"),
        json!(["packages/app", "packages/base", "packages/bridge"])
    );
    assert_eq!(
        attr("app__build", "task_inputs"),
        json!(["packages/app/.env*", "global.txt", "global.txt/**/*"])
    );
    assert_eq!(
        attr("app__build", "env_inherit"),
        json!(["TURBO_OWNED_ABSENT", "APP_MODE"])
    );
    assert_eq!(
        attr("app__build", "global_inputs"),
        json!(["global.txt", "package.json"])
    );
    assert!(struo_frontend::validate_workspace(workspace.path())
        .unwrap()
        .is_empty());
}

#[test]
fn owned_graph_rejects_unsupported_semantics_instead_of_falling_back() {
    for (config, attribute) in [
        (json!({"tasks":{"build":{"with":["dev"]}}}), "with"),
        (
            json!({"tasks":{"build":{"inputs":[{"mode":"jit", "globs":["**"]}]}}}),
            "inputs",
        ),
        (json!({"tasks":{"build":{"envMode":"loose"}}}), "envMode"),
        (
            json!({"tasks":{"build":{"dependsOn":["build"]}}}),
            "dependsOn",
        ),
        (
            json!({"tasks":{"build":{"dependsOn":["missing"]}}}),
            "dependsOn",
        ),
        (
            json!({"futureFlags":{"experimentalTaskExecution":true}, "tasks":{}}),
            "futureFlags",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(
            workspace.path().join("package.json"),
            r#"{"name":"root","packageManager":"npm@11.0.0","workspaces":["app"]}"#,
        )
        .unwrap();
        fs::create_dir(workspace.path().join("app")).unwrap();
        fs::write(
            workspace.path().join("app/package.json"),
            r#"{"name":"app","scripts":{"build":"echo app"}}"#,
        )
        .unwrap();
        fs::write(workspace.path().join("turbo.json"), config.to_string()).unwrap();
        let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        assert_eq!(
            targets.len(),
            1,
            "unsupported graphs must not emit partial tasks"
        );
        let diagnostics = &targets[0].diagnostics;
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, "turbo.unsupported");
        assert_eq!(diagnostics[0].attribute.as_deref(), Some(attribute));
        assert!(!diagnostics[0].repairs.is_empty());
    }
}

fn oracle_workspace() -> TempDir {
    match std::env::var("STRUO_TURBO_VARIANT").as_deref() {
        Ok("dependency-protocols") => dependency_protocol_workspace(),
        Ok("pnpm-unlinked") => linking_workspace("pnpm@10.34.9", None),
        Ok("pnpm-linked") => linking_workspace("pnpm@10.34.9", Some(true)),
        Ok("pnpm-deep") => {
            let workspace = linking_workspace("pnpm@10.34.9", None);
            fs::write(
                workspace.path().join(".npmrc"),
                "link-workspace-packages=deep\n",
            )
            .unwrap();
            workspace
        }
        Ok("env") => {
            let workspace = owned_workspace();
            fs::write(
                workspace.path().join("packages/app/package.json"),
                json!({"name":"app", "scripts":{"build":"echo app"}, "dependencies":{"next":"*"}})
                    .to_string(),
            )
            .unwrap();
            fs::write(workspace.path().join("packages/app/turbo.json"), json!({"extends":["//"], "tasks":{"build":{"env":["CUSTOM_*", "!CUSTOM_EXCLUDED", "NEXT_PUBLIC_EXPLICIT"]}}}).to_string()).unwrap();
            fs::write(
                workspace.path().join("turbo.jsonc"),
                json!({"globalEnv":["!NEXT_PUBLIC_GLOBAL*"], "tasks":{"build":{}}}).to_string(),
            )
            .unwrap();
            workspace
        }
        Ok("npm") => linking_workspace("npm@11.0.0", None),
        Ok("yarn") => linking_workspace("yarn@1.22.22", None),
        Ok("bun") => linking_workspace("bun@1.3.0", None),
        Ok("global") => global_workspace(),
        _ => owned_workspace(),
    }
}

#[test]
#[ignore = "requires STRUO_TURBO_ORACLE pointing at pinned native Turbo; optional STRUO_TURBO_PROJECT"]
#[allow(clippy::too_many_lines)]
fn owned_graph_matches_native_oracle_and_records_loading_timings() {
    use std::process::Command;
    use std::time::Instant;

    let fixture = oracle_workspace();
    let project = std::env::var_os("STRUO_TURBO_PROJECT").map(std::path::PathBuf::from);
    let root = project.as_deref().unwrap_or(fixture.path());
    let oracle = std::env::var_os("STRUO_TURBO_ORACLE").expect("STRUO_TURBO_ORACLE");
    let run = |args: &[&str]| {
        let started = Instant::now();
        let output = Command::new(&oracle)
            .args(args)
            .current_dir(root)
            .env("TURBO_TELEMETRY_DISABLED", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        let start = text.find('{').unwrap();
        let value: serde_json::Value = serde_json::from_str(&text[start..]).unwrap();
        (value, started.elapsed())
    };
    let started = Instant::now();
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(root).unwrap();
    let native_entry = engine.load_graph_workspace(root).unwrap();
    let unrelated = native_entry
        .iter()
        .filter(|target| !target.kind.starts_with("turbo_"))
        .collect::<Vec<_>>();
    eprintln!(
        "Public native discovery: {} total targets, {} non-Turbo targets, non-Turbo diagnostics {:?}",
        native_entry.len(),
        unrelated.len(),
        unrelated
            .iter()
            .flat_map(|target| &target.diagnostics)
            .map(|diagnostic| &diagnostic.code)
            .collect::<Vec<_>>()
    );
    let turbo_graph = |graph: Vec<struo_frontend::GraphTarget>| {
        graph
            .into_iter()
            .filter(|target| target.kind.starts_with("turbo_") && target.label.package.is_empty())
            .collect::<Vec<_>>()
    };
    let owned = turbo_graph(native_entry);
    assert!(
        owned.iter().all(|target| target.diagnostics.is_empty()),
        "{owned:?}"
    );
    let cold = started.elapsed();
    let mut warm = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let loaded = turbo_graph(engine.load_graph_workspace(root).unwrap());
        warm.push(started.elapsed());
        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(&owned).unwrap()
        );
    }
    let (query, query_time) = run(&[
        "query",
        "query { packages { items { name path allDependencies { items { name } } } } }",
    ]);
    let requested = std::env::var("STRUO_TURBO_TASKS").unwrap_or_else(|_| "build,test,lint".into());
    let mut args = vec!["run"];
    args.extend(requested.split(','));
    args.extend(["--dry=json", "--cache=local:,remote:", "--output-logs=none"]);
    let (dry, dry_time) = run(&args);
    if std::env::var("STRUO_TURBO_VARIANT").as_deref() == Ok("dependency-protocols") {
        report_dependency_protocol_edges(&dry, &owned);
    }
    let native_warm = run(&args).1;
    let graph_file = root.join("struo-turbo-oracle-graph.json");
    assert!(
        !graph_file.exists(),
        "oracle requires disposable checkout without an oracle snapshot"
    );
    fs::write(
        &graph_file,
        json!({"packages":query["data"]["packages"]["items"], "dry":dry}).to_string(),
    )
    .unwrap();
    let manifest = root.join("struo.star");
    assert!(!manifest.exists(), "oracle declares its own target");
    fs::write(
        &manifest,
        "turbo_workspace(name = 'turbo', graph_file = 'struo-turbo-oracle-graph.json')\n",
    )
    .unwrap();
    let seeds = struo_frontend::load_workspace(root);
    fs::remove_file(&manifest).unwrap();
    let seeds = seeds.unwrap();
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(root).unwrap();
    let expected = engine.load_graph_workspace_from_targets(root, seeds);
    fs::remove_file(&graph_file).unwrap();
    let expected = expected.unwrap();
    assert_turbo_graph_equivalent(&owned, &expected);
    eprintln!(
        "Turbo parity: {} targets; owned first {cold:?}; warm {warm:?}; native query {query_time:?}; dry first {dry_time:?}; dry warm {native_warm:?}",
        owned.len()
    );
}

fn assert_turbo_graph_equivalent(
    owned: &[struo_frontend::GraphTarget],
    expected: &[struo_frontend::GraphTarget],
) {
    fn canonical(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Array(values) => {
                for item in values.iter_mut() {
                    canonical(item);
                }
                values.sort_by_cached_key(std::string::ToString::to_string);
            }
            serde_json::Value::Object(values) => {
                for item in values.values_mut() {
                    canonical(item);
                }
            }
            _ => {}
        }
    }
    let mut actual = serde_json::to_value(owned).unwrap();
    let mut expected = serde_json::to_value(expected).unwrap();
    for graph in [&mut actual, &mut expected] {
        let seed = graph
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|target| target["label"]["id"] == "turbo")
            .unwrap();
        seed.as_object_mut().unwrap().remove("srcs");
        let attrs = seed["attrs"].as_object_mut().unwrap();
        attrs.remove("graph_file");
        attrs.remove("resolver_inputs");
    }
    canonical(&mut actual);
    canonical(&mut expected);
    for target in expected.as_array().unwrap() {
        let id = &target["label"]["id"];
        let actual = actual
            .as_array()
            .unwrap()
            .iter()
            .find(|target| &target["label"]["id"] == id)
            .unwrap_or_else(|| panic!("Missing target {id}"));
        assert_eq!(actual, target, "Complete target contract differs for {id}");
    }
    assert_eq!(actual, expected);
}

#[cfg(unix)]
#[test]
fn package_scripts_turbo_json_does_not_configure_are_not_targets() {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    fs::create_dir_all(root.join("node_modules/turbo/bin")).unwrap();
    fs::create_dir_all(root.join("app")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","packageManager":"npm@11.0.0","workspaces":["app"]}"#,
    )
    .unwrap();
    fs::write(
        root.join("app/package.json"),
        r#"{"name":"app","scripts":{"build":"node build.js","test":"node test.js"}}"#,
    )
    .unwrap();
    fs::write(root.join("turbo.json"), "{\"tasks\": {\"build\": {}}}").unwrap();
    fs::write(
        root.join("node_modules/turbo/bin/turbo"),
        "require('node:fs').writeFileSync('native-loader-called', 'forbidden'); process.exit(99)",
    )
    .unwrap();

    let targets = struo_frontend::load_graph_workspace(root).unwrap();
    let mut names = targets
        .iter()
        .map(|target| target.label.id.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["app__build", "turbo"]);
    assert!(!root.join("native-loader-called").exists());
}

#[test]
fn coverage_opt_in_reaches_only_generated_test_targets() {
    let workspace = TempDir::new().unwrap();
    fs::create_dir(workspace.path().join("app")).unwrap();
    fs::write(workspace.path().join("app/product.js"), "export default 42").unwrap();
    let graph = json!({"packages": [], "dry": {"tasks": [
        task("app#build", "app", "compile", &[]),
        task("app#test", "app", "vitest run", &[])
    ]}});
    for enabled in [false, true] {
        write_seed(&workspace, &graph);
        let manifest = workspace.path().join("struo.star");
        fs::write(
            &manifest,
            format!(
                "turbo_workspace(name = 'turbo', graph_file = 'graph.json', coverage_per_test = {}, coverage_sources = ['app/product.js'])\n",
                if enabled { "True" } else { "False" }
            ),
        )
        .unwrap();
        let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let test = targets.iter().find(|t| t.label.id == "app__test").unwrap();
        assert_eq!(
            test.attrs
                .get("coverage_per_test")
                .map(|v| serde_json::to_value(v).unwrap()),
            enabled.then_some(json!(true))
        );
        if enabled {
            assert_eq!(
                serde_json::to_value(&test.attrs["coverage_sources"]).unwrap(),
                json!(["app/product.js"])
            );
        }
        let build = targets.iter().find(|t| t.label.id == "app__build").unwrap();
        assert!(!build.attrs.contains_key("coverage_per_test"));
        let diagnostics = struo_frontend::validate_workspace(workspace.path()).unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
}

#[test]
fn resolver_bridges_scriptless_tasks_and_maps_package_paths() {
    let workspace = TempDir::new().unwrap();
    for path in ["apps/web", "packages/ui", "packages/config"] {
        fs::create_dir_all(workspace.path().join(path)).unwrap();
        fs::write(workspace.path().join(path).join("package.json"), "{}").unwrap();
    }
    let mut web_build = task(
        "web#build",
        "apps/web",
        "next build",
        &["ui#build", "config#build"],
    );
    web_build["resolvedTaskDefinition"]["outputs"] = json!([
        ".next/**",
        "!.next/cache/**",
        "../../reports/web.json",
        "../../../outside/**"
    ]);
    web_build["resolvedTaskDefinition"]["inputs"] = json!([
        "!README.md",
        "../../.env",
        "gen/",
        "src/**/*.{ts,tsx}",
        ".env.{local,test}"
    ]);
    web_build["environmentVariables"] = json!({
        "specified": {"env": ["API_URL", "NEXT_PUBLIC_*"], "passThroughEnv": ["AWS_TOKEN"]},
        "configured": ["NEXT_PUBLIC_HOST=abc"], "inferred": [], "passthrough": null,
    });
    let mut deploy = task("web#deploy", "apps/web", "vercel deploy", &["web#build"]);
    deploy["resolvedTaskDefinition"]["cache"] = json!(false);
    let mut format = task("//#format", "", "prettier --check .", &[]);
    format["resolvedTaskDefinition"]["inputs"] = json!(["."]);
    let mut dev = task("web#dev", "apps/web", "next dev", &[]);
    dev["resolvedTaskDefinition"]["persistent"] = json!(true);
    let graph = json!({
        "packages": [
            {"name": "//", "path": "", "allDependencies": {"items": [{"name": "//"}]}},
            {"name": "web", "path": "apps/web", "allDependencies": {"items": [{"name": "//"}, {"name": "ui"}, {"name": "config"}]}},
            {"name": "ui", "path": "packages/ui", "allDependencies": {"items": [{"name": "//"}, {"name": "config"}]}},
            {"name": "config", "path": "packages/config", "allDependencies": {"items": [{"name": "//"}]}},
        ],
        "dry": {
            "globalCacheInputs": {
                "files": {".env": "hash"},
                "environmentVariables": {"specified": {"env": ["CI_FLAG"]}, "configured": []},
            },
            "tasks": [
                web_build,
                deploy,
                dev,
                // `config` has no build script: its task is a transit node that
                // web must see through to reach what it depends on.
                task("config#build", "packages/config", "<NONEXISTENT>", &["config#generate"]),
                task("config#generate", "packages/config", "node generate.js", &[]),
                task("ui#build", "packages/ui", "tsc", &["config#build"]),
                format,
            ],
        },
    });
    write_seed(&workspace, &graph);

    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let mut names = targets
        .iter()
        .map(|target| target.label.id.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "config__generate",
            "root__format",
            "turbo",
            "ui__build",
            "web__build",
            "web__deploy"
        ]
    );
    let find = |id: &str| targets.iter().find(|target| target.label.id == id).unwrap();
    let attr = |id: &str, name: &str| serde_json::to_value(&find(id).attrs[name]).unwrap();

    let mut web_deps = find("web__build").deps.clone();
    web_deps.sort_unstable();
    assert_eq!(web_deps, ["config__generate", "ui__build"]);
    assert_eq!(
        attr("web__build", "outputs"),
        json!([
            "apps/web/.next/**",
            "!apps/web/.next/cache/**",
            "reports/web.json"
        ])
    );
    assert_eq!(
        attr("web__build", "task_inputs"),
        json!([
            ".env",
            ".env/**/*",
            "apps/web/gen",
            "apps/web/gen/**/*",
            "apps/web/src/**/*.ts",
            "apps/web/src/**/*.tsx",
            "apps/web/.env.local",
            "apps/web/.env.local/**/*",
            "apps/web/.env.test",
            "apps/web/.env.test/**/*"
        ])
    );
    assert_eq!(attr("root__format", "task_inputs"), json!(["**/*"]));
    assert_eq!(
        attr("web__build", "source_dirs"),
        json!(["apps/web", "packages/ui", "packages/config"])
    );
    assert_eq!(attr("root__format", "source_dirs"), json!([""]));
    assert_eq!(attr("web__build", "other_packages"), json!([]));
    assert_eq!(attr("ui__build", "other_packages"), json!(["web"]));
    assert_eq!(
        attr("web__build", "env_inherit"),
        json!(["CI_FLAG", "API_URL", "AWS_TOKEN", "NEXT_PUBLIC_HOST"])
    );
    assert_eq!(attr("web__build", "global_inputs"), json!([".env"]));
    assert_eq!(attr("web__deploy", "cache"), json!(false));
    assert_eq!(attr("web__build", "package"), json!("web"));

    let diagnostics = struo_frontend::validate_workspace(workspace.path()).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A remote worker receives only an action's declared inputs. Running each
// action in an empty directory populated from those inputs proves the task
// carries its sources and its dependencies' outputs, and that it uses no
// command setup a remote provider would reject.
#[cfg(unix)]
#[test]
fn tasks_run_from_declared_inputs_alone_and_snapshot_matching_outputs() {
    use std::path::Path;
    use std::process::Command;
    use struo_frontend::analysis::{AnalysisEngine, DeclaredAction};

    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    fs::create_dir_all(root.join("packages/lib/src")).unwrap();
    fs::create_dir_all(root.join("apps/app")).unwrap();
    fs::write(root.join("packages/lib/package.json"), "{}").unwrap();
    fs::write(root.join("apps/app/package.json"), "{}").unwrap();
    fs::write(root.join("packages/lib/src/value.txt"), "42").unwrap();
    fs::write(root.join("tsconfig.base.json"), "{}").unwrap();
    fs::create_dir_all(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../packages/lib", root.join("node_modules/lib")).unwrap();
    std::os::unix::fs::symlink("../apps/app", root.join("node_modules/app")).unwrap();
    fs::create_dir_all(root.join("node_modules/.pnpm/node_modules")).unwrap();
    std::os::unix::fs::symlink(
        "../../../apps/app",
        root.join("node_modules/.pnpm/node_modules/app"),
    )
    .unwrap();
    fs::write(root.join("README.md"), "not an input").unwrap();
    fs::write(
        root.join("packages/lib/build.js"),
        "const fs = require('node:fs');\nfs.mkdirSync('dist/maps', { recursive: true });\nfs.writeFileSync('dist/value.txt', fs.readFileSync('src/value.txt'));\nfs.writeFileSync('dist/info.json', '{}');\nfs.writeFileSync('dist/maps/value.txt', 'map');\nfs.writeFileSync('build.log', 'log');\n",
    )
    .unwrap();
    fs::write(
        root.join("apps/app/build.js"),
        "const fs = require('node:fs');\nfs.mkdirSync('out', { recursive: true });\nfs.writeFileSync('out/app.txt', 'app ' + fs.readFileSync(require.resolve('lib/dist/value.txt')) + ' ' + fs.existsSync('../../tsconfig.base.json'));\n",
    )
    .unwrap();
    let mut lib = task("lib#build", "packages/lib", "node build.js", &[]);
    lib["resolvedTaskDefinition"]["outputs"] =
        json!(["dist/**/*.txt", "dist/**/*.json", "!dist/maps/**"]);
    let mut app = task("app#build", "apps/app", "node build.js", &["lib#build"]);
    app["resolvedTaskDefinition"]["outputs"] = json!(["out/**", "out/**/*", "out/*.txt"]);
    write_seed(
        &workspace,
        &json!({
            "packages": [
                {"name": "lib", "path": "packages/lib", "allDependencies": {"items": []}},
                {"name": "app", "path": "apps/app", "allDependencies": {"items": [{"name": "lib"}]}},
            ],
            "dry": {"tasks": [lib, app]},
        }),
    );

    let engine = AnalysisEngine::for_workspace(root).unwrap();
    let targets = engine.load_graph_workspace(root).unwrap();
    let analyze = |id: &str, deps: &[serde_json::Value]| {
        let target = targets.iter().find(|t| t.label.id == id).unwrap();
        let mut result = engine
            .analyze_target_verb(target, root, deps, "build")
            .unwrap();
        let provider = result.provider.clone();
        let action = result.actions.remove(
            result
                .actions
                .iter()
                .position(|a| !a.argv.is_empty())
                .unwrap(),
        );
        assert!(action.clean_paths.is_empty() && action.create_dirs.is_empty());
        assert!(action.stdout.is_none() && action.stderr.is_none());
        (action, provider)
    };
    let copy_tree = |from: &Path, to: &Path| {
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        let status = Command::new("cp")
            .arg("-R")
            .arg(from)
            .arg(to)
            .status()
            .unwrap();
        assert!(status.success());
    };
    let run_isolated = |action: &DeclaredAction, worker: &Path| {
        for input in &action.inputs {
            let relative = Path::new(input)
                .strip_prefix(root)
                .unwrap_or(Path::new(input));
            if root.join(relative).exists() && !worker.join(relative).exists() {
                copy_tree(&root.join(relative), &worker.join(relative));
            }
        }
        let output = Command::new(&action.argv[0])
            .args(&action.argv[1..])
            .current_dir(worker)
            .envs(&action.env)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };

    let (lib_action, lib_provider) = analyze("lib__build", &[]);
    let lib_worker = TempDir::new().unwrap();
    run_isolated(&lib_action, lib_worker.path());
    let declares = |action: &DeclaredAction, path: &str| {
        action.inputs.iter().any(|input| input.ends_with(path))
    };
    assert!(!declares(&lib_action, "README.md"));
    assert!(declares(&lib_action, "node_modules/lib"));
    assert!(!declares(&lib_action, "node_modules/app"));
    assert!(!declares(&lib_action, ".pnpm/node_modules/app"));
    let snapshot = &lib_action.outputs[0];
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(lib_worker.path().join(snapshot).join("manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest,
        json!([
            {"path": "packages/lib/dist/info.json", "kind": "file"},
            {"path": "packages/lib/dist/value.txt", "kind": "file"}
        ])
    );

    // The coordinator receives only the declared snapshot back from the worker.
    copy_tree(&lib_worker.path().join(snapshot), &root.join(snapshot));

    let (app_action, _) = analyze("app__build", &[lib_provider]);
    assert!(!app_action
        .inputs
        .iter()
        .any(|input| input.contains("packages/lib/dist")));
    let app_worker = TempDir::new().unwrap();
    run_isolated(&app_action, app_worker.path());
    assert_eq!(
        fs::read_to_string(app_worker.path().join("apps/app/out/app.txt")).unwrap(),
        "app 42 true"
    );
    let app_manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(
            app_worker
                .path()
                .join(&app_action.outputs[0])
                .join("manifest.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        app_manifest,
        json!([{"path": "apps/app/out", "kind": "tree"}])
    );
}
