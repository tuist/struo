use std::fs;

use serde_json::json;
use tempfile::TempDir;

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "keep installed-package fixtures and selected-inventory assertions together"
)]
fn installed_dependency_inventory_uses_selected_manifests_not_lockfile_versions() {
    for (kind, attrs) in [
        (
            "nx_task",
            "project = 'app', task = 'build', project_root = 'app'",
        ),
        (
            "turbo_task",
            "package = 'app', task = 'build', command = 'compile', source_dirs = ['app']",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(
            workspace.path().join("struo.star"),
            format!("{kind}(name = 'app', srcs = ['asset.bin'], {attrs})\n"),
        )
        .unwrap();
        fs::File::create(workspace.path().join("asset.bin"))
            .unwrap()
            .set_len(20 * 1024 * 1024)
            .unwrap();
        fs::write(
            workspace.path().join("package-lock.json"),
            r#"{"packages":{"node_modules/library":{"name":"library","version":"99.0.0"}}}"#,
        )
        .unwrap();
        for (path, manifest) in [
            (
                "node_modules/library",
                json!({"name":"library", "version":"1.4.0", "license":"MIT OR Apache-2.0"}),
            ),
            (
                "node_modules/library/node_modules/library",
                json!({"name":"library", "version":"2.7.0"}),
            ),
            (
                "app/node_modules/@scope/scoped",
                json!({"name":"@scope/scoped", "version":"3.2.1"}),
            ),
            (
                "node_modules/.pnpm/transitive@4.8.0/node_modules/transitive",
                json!({"name":"transitive", "version":"4.8.0"}),
            ),
            (
                "other/node_modules/unselected",
                json!({"name":"unselected", "version":"5.0.0"}),
            ),
            (
                "node_modules/malformed",
                json!({"name":"malformed", "version":17}),
            ),
        ] {
            fs::create_dir_all(workspace.path().join(path)).unwrap();
            fs::write(
                workspace.path().join(path).join("package.json"),
                manifest.to_string(),
            )
            .unwrap();
        }
        fs::create_dir_all(workspace.path().join("node_modules/broken")).unwrap();
        fs::write(
            workspace.path().join("node_modules/broken/package.json"),
            "not JSON",
        )
        .unwrap();
        fs::create_dir_all(workspace.path().join("node_modules/unreadable")).unwrap();
        fs::write(
            workspace
                .path()
                .join("node_modules/unreadable/package.json"),
            [0xff],
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            "../other",
            workspace.path().join("node_modules/linked-workspace"),
        )
        .unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let diagnostics =
            struo_frontend::validate_workspace_graph(workspace.path(), &graph).unwrap();
        assert!(diagnostics.is_empty(), "{kind}: {diagnostics:?}");
        let target = graph
            .iter()
            .find(|target| target.label.id == "app")
            .unwrap();
        let inventory = serde_json::to_value(&target.attrs["_dependency_inventories"]).unwrap();
        let records = inventory.as_array().unwrap();
        assert_eq!(records[0]["complete"], "false", "{kind}");
        let mut packages: Vec<_> = records
            .iter()
            .skip(1)
            .map(|record| {
                assert!(record.get("osv_ecosystem").is_none());
                assert_eq!(record["source_id"].as_str().unwrap().len(), 64);
                (
                    record["name"].as_str().unwrap(),
                    record["version"].as_str().unwrap(),
                )
            })
            .collect();
        packages.sort_unstable();
        assert_eq!(
            packages,
            [
                ("@scope/scoped", "3.2.1"),
                ("library", "1.4.0"),
                ("library", "2.7.0"),
                ("transitive", "4.8.0")
            ],
            "{kind}"
        );
        let library = records
            .iter()
            .find(|record| record["version"] == "1.4.0")
            .unwrap();
        assert_eq!(library["license_declaration"], "MIT OR Apache-2.0");
        assert_eq!(
            library["license_provenance"],
            "installed-package.json#license"
        );
    }
}

#[test]
fn coverage_opt_in_reaches_only_generated_test_targets() {
    let workspace = TempDir::new().unwrap();
    fs::create_dir(workspace.path().join("app")).unwrap();
    fs::write(workspace.path().join("app/product.js"), "export default 42").unwrap();
    let graph = json!({"nodes": {"app": {"type": "app", "data": {
        "root": "app", "targets": {
            "build": {"executor": "nx:run-commands", "options": {"command": "compile"}},
            "test": {"executor": "nx:run-commands", "options": {"command": "jest"}}
        }
    }}}, "dependencies": {}});
    fs::write(workspace.path().join("graph.json"), graph.to_string()).unwrap();
    for enabled in [false, true] {
        fs::write(workspace.path().join("struo.star"), format!(
            "nx_workspace(name = 'nx', graph_file = 'graph.json', coverage_per_test = {}, coverage_sources = ['app/product.js'])\n",
            if enabled { "True" } else { "False" }
        )).unwrap();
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
fn task_filter_preserves_transitive_dependencies_without_including_unrelated_tasks() {
    let workspace = TempDir::new().unwrap();
    for path in ["apps/app", "libs/bridge", "libs/lib"] {
        fs::create_dir_all(workspace.path().join(path)).unwrap();
        fs::write(workspace.path().join(path).join("index.js"), "").unwrap();
    }
    fs::write(
        workspace.path().join("struo.star"),
        r#"nx_workspace(
    name = "nx",
    graph_file = "graph.json",
    targets = ["build"],
)
"#,
    )
    .unwrap();
    let graph = json!({"graph": {
        "nodes": {
            "app": {"type": "app", "data": {"root": "apps/app", "targets": {
                "build": {
                    "dependsOn": ["compile", "^build", "absent", "^absent"],
                    "outputs": ["dist/common"],
                    "executor": "nx:run-commands",
                    "options": {
                        "commands": [{"command": "setup", "forwardAllArgs": false}, "compile"],
                        "args": ["--mode=production", "--workers=1"]
                    }
                },
                "compile": {"dependsOn": [
                    {"target": "generate", "projects": ["lib"]},
                    {"target": "generate", "projects": "dependencies"}
                ]},
                "deploy": {"outputs": ["dist/archive", "dist/common"]}
            }}},
            "bridge": {"type": "lib", "data": {"root": "libs/bridge", "targets": {}}},
            "lib": {"type": "lib", "data": {"root": "libs/lib", "targets": {
                "build": {"dependsOn": ["generate"], "outputs": ["dist/lib", "dist/common"]},
                "generate": {"executor": "nx:run-script", "metadata": {"runCommand": "npm run generate"}},
                "release": {}
            }}}
        },
        "dependencies": {
            "app": [{"target": "bridge", "type": "static"}],
            "bridge": [{"target": "lib", "type": "static"}, {"target": "app", "type": "static"}]
        }
    }});
    fs::write(workspace.path().join("graph.json"), graph.to_string()).unwrap();

    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let mut names = targets
        .iter()
        .map(|target| target.label.id.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "app__build",
            "app__compile",
            "lib__build",
            "lib__generate",
            "nx"
        ]
    );
    let app_build = targets
        .iter()
        .find(|target| target.label.id == "app__build")
        .unwrap();
    assert!(app_build.deps.contains(&"lib__build".to_owned()));
    for target in targets.iter().filter(|target| target.label.id != "nx") {
        assert_eq!(
            serde_json::to_value(&target.attrs["workspace_outputs"]).unwrap(),
            json!(["dist/archive", "dist/common", "dist/lib"]),
            "{}",
            target.label.id,
        );
    }
    assert_eq!(
        serde_json::to_value(&app_build.attrs["commands"]).unwrap(),
        json!(["setup", "compile --mode=production --workers=1"])
    );
    let generator = targets
        .iter()
        .find(|target| target.label.id == "lib__generate")
        .unwrap();
    assert_eq!(
        serde_json::to_value(&generator.attrs["command_cwd"]).unwrap(),
        json!("libs/lib")
    );
    let diagnostics = struo_frontend::validate_workspace(workspace.path()).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn command_environments_convert_scalars_like_node() {
    let workspace = TempDir::new().unwrap();
    fs::create_dir_all(workspace.path().join("app")).unwrap();
    fs::write(workspace.path().join("app/index.js"), "").unwrap();
    fs::write(
        workspace.path().join("struo.star"),
        "nx_workspace(name = 'nx', graph_file = 'graph.json')\n",
    )
    .unwrap();
    let env = json!({
        "PORT": 3000, "WHOLE": 2.0, "RATIO": 3.14159265, "DEBUG": true, "QUIET": false,
        "EMPTY": null, "QUOTED": "007"
    });
    fs::write(
        workspace.path().join("graph.json"),
        json!({"graph": {"nodes": {"app": {"name": "app", "type": "app", "data": {
            "root": "app",
            "targets": {
                "build": {"executor": "nx:run-commands", "options": {"command": "tool", "env": env}},
                "lint": {
                    "executor": "nx:run-script",
                    "options": {"script": "lint", "env": env},
                    "metadata": {"runCommand": "npm run lint"}
                }
            }
        }}}, "dependencies": {"app": []}}})
        .to_string(),
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let diagnostics = struo_frontend::validate_workspace_graph(workspace.path(), &graph).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for id in ["app__build", "app__lint"] {
        let target = graph.iter().find(|target| target.label.id == id).unwrap();
        assert_eq!(
            serde_json::to_value(&target.attrs["command_env"]).unwrap(),
            json!({
                "PORT": "3000", "WHOLE": "2", "RATIO": "3.14159265", "DEBUG": "true", "QUIET": "false",
                "EMPTY": "null", "QUOTED": "007"
            }),
            "{id}"
        );
    }
}

#[test]
fn plugin_outputs_resolve_nested_default_configuration_options() {
    let workspace = TempDir::new().unwrap();
    fs::create_dir_all(workspace.path().join("app")).unwrap();
    fs::write(workspace.path().join("app/index.js"), "").unwrap();
    fs::write(
        workspace.path().join("struo.star"),
        r#"nx_workspace(
    name = "nx",
    graph_file = "graph.json",
)
"#,
    )
    .unwrap();
    let graph = json!({"nodes": {"app": {"type": "app", "data": {
        "root": "app", "targets": {"build": {
            "executor": "example:compile",
            "defaultConfiguration": "production",
            "options": {"outputPath": {"base": "dist/debug"}},
            "configurations": {"production": {"outputPath": {"base": "dist/release"}}},
            "inputs": [{"env": "BUILD_MODE"}],
            "outputs": ["{options.outputPath.base}"]
        }, "lint": {"outputs": ["{workspaceRoot}/dist/{workspaceRoot??,index}.js"]}}
    }}}, "dependencies": {}});
    fs::write(workspace.path().join("graph.json"), graph.to_string()).unwrap();
    let targets = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let app = targets.iter().find(|t| t.label.id == "app__build").unwrap();
    assert_eq!(
        serde_json::to_value(&app.attrs["runnable"]).unwrap(),
        json!(true)
    );
    assert_eq!(
        serde_json::to_value(&app.attrs["outputs"]).unwrap(),
        json!(["dist/release"])
    );
    assert_eq!(
        serde_json::to_value(&app.attrs["env_inherit"]).unwrap(),
        json!(["BUILD_MODE"])
    );
    let encoded = serde_json::to_value(&app.attrs["executor_graph"]).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(encoded.as_str().unwrap()).unwrap(),
        graph
    );
    let diagnostics = struo_frontend::validate_workspace(workspace.path()).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[cfg(unix)]
#[test]
fn test_tasks_report_suite_success_and_failure_without_hashing_generated_outputs() {
    use std::process::Command;
    use struo_frontend::analysis::{AnalysisEngine, DeclaredActionOperation};

    let workspace = TempDir::new().unwrap();
    fs::create_dir_all(workspace.path().join("app/generated")).unwrap();
    fs::create_dir_all(workspace.path().join("shared")).unwrap();
    fs::write(workspace.path().join("shared/config.json"), "{}").unwrap();
    fs::write(
        workspace.path().join("app/generated/result.txt"),
        "generated",
    )
    .unwrap();
    fs::write(
        workspace.path().join("struo.star"),
        r#"nx_workspace(
    name = "nx",
    graph_file = "graph.json",
)
"#,
    )
    .unwrap();
    for (exit_code, expected) in [(0, "passed"), (7, "failed")] {
        let graph = json!({"nodes": {"app": {"type": "app", "data": {
            "root": "app", "targets": {
                "test": {"executor": "nx:run-commands", "options": {"cwd": "app", "command": format!("exit {exit_code}")}},
                "generate": {"outputs": ["{projectRoot}/generated"]}
            }
        }}}, "dependencies": {}});
        fs::write(workspace.path().join("graph.json"), graph.to_string()).unwrap();
        let engine = AnalysisEngine::for_workspace(workspace.path()).unwrap();
        let targets = engine.load_graph_workspace(workspace.path()).unwrap();
        let target = targets.iter().find(|t| t.label.id == "app__test").unwrap();
        assert_eq!(target.kind, "nx_test");
        assert_eq!(
            target
                .verbs
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["build", "test", "test-discovery", "affected-inputs"]
        );
        let seed = targets.iter().find(|t| t.label.id == "nx").unwrap();
        assert_eq!(
            serde_json::to_value(&seed.attrs["_default_test_roots"]).unwrap(),
            json!(["app__test"])
        );
        let result = engine
            .analyze_target_verb(target, workspace.path(), &[], "test")
            .unwrap();
        let info = &result.provider["test_info"];
        assert_eq!(info["sharding"]["granularity"], "target");
        assert_eq!(info["listing"]["supported"], false);
        let action = result.actions.iter().find(|a| !a.argv.is_empty()).unwrap();
        assert!(action
            .inputs
            .iter()
            .any(|p| p.ends_with("shared/config.json")));
        assert!(!action
            .inputs
            .iter()
            .any(|p| p.ends_with("generated/result.txt")));
        let results = workspace
            .path()
            .join(info["outputs"]["results"].as_str().unwrap());
        fs::create_dir_all(results.parent().unwrap()).unwrap();
        for written in &result.actions {
            if let Some(DeclaredActionOperation::WriteFile { path, bytes }) = &written.operation {
                fs::write(workspace.path().join(path), bytes).unwrap();
            }
        }
        let output = Command::new(&action.argv[0])
            .args(&action.argv[1..])
            .current_dir(workspace.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit_code), "{output:?}");
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(results).unwrap()).unwrap();
        assert_eq!(report["status"], expected);
        assert_eq!(report["summary"]["total"], 1);
        assert_eq!(report["cases"][0]["status"], expected);
    }
}
