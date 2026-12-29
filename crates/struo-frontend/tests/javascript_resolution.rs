use std::fs;
use std::path::Path;

use base64::Engine as _;
use serde_json::{json, Value};
use sha2::Digest as _;
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};

fn evaluate(expression: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("prelude");
    let source = [
        "common.star",
        "javascript_semver.star",
        "javascript_dependencies.star",
        "javascript_lifecycle.star",
        "javascript_resolution.star",
        "javascript_yarn_resolution.star",
        "javascript_npm_resolution.star",
        "javascript_bun_resolution.star",
        "javascript_berry_resolution.star",
        "javascript_berry.star",
        "javascript_registry.star",
    ]
    .map(|file| fs::read_to_string(root.join(file)).unwrap())
    .join("\n");
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse(
            "resolution.star",
            format!("{source}\nresult = _json_encode({expression})\n"),
            &Dialect::Standard,
        )
        .unwrap();
        Evaluator::new(&module)
            .eval_module(ast, &struo_frontend::analysis::globals_for_prelude())
            .unwrap();
        serde_json::from_str(module.get("result").unwrap().unpack_str().unwrap()).unwrap()
    })
}

#[test]
fn script_programs_track_the_lockfile_only_for_npm() {
    use struo_frontend::analysis::{AnalysisEngine, AnalysisOptions};
    use struo_frontend::LoadingInputs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let engine = AnalysisEngine::for_target_kinds(
        root,
        AnalysisOptions::default(),
        &["script_file".into()].into(),
    )
    .unwrap();
    for (extra, expected) in [("", false), ("# struo use \"npm:vitest\"\n", true)] {
        fs::write(
            root.join("test.sh"),
            format!("#!/bin/sh\n# struo use \"node@22.24.0\"\n{extra}node --version\n"),
        )
        .unwrap();
        let target = struo_frontend::script_target(root, "test.sh", &mut LoadingInputs::default())
            .unwrap()
            .unwrap();
        let graph = struo_frontend::graph_from_targets(&[target]);
        let result = engine
            .analyze_target_verb(&graph[0], root, &[], "affected-inputs")
            .unwrap();
        let inputs = result.provider["affected_inputs"].as_array().unwrap();
        assert_eq!(inputs.contains(&json!("package-lock.json")), expected);
    }
}

#[test]
fn script_programs_reject_overlapping_package_directories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let layout = evaluate("_JS_LAYOUT_SCRIPT");
    fs::write(root.join("layout.mjs"), layout.as_str().unwrap()).unwrap();
    fs::create_dir(root.join("pkg")).unwrap();
    fs::write(root.join("pkg/package.json"), "{}").unwrap();
    let copy = "C\tnode_modules/pkg\tpkg\n";
    let run = |plan: &str| {
        fs::write(root.join("layout.tsv"), plan).unwrap();
        std::process::Command::new("node")
            .current_dir(root)
            .args(["layout.mjs", "layout.tsv", "out", "--programs"])
            .output()
            .unwrap()
    };
    assert!(run(copy).status.success());
    let duplicate = run(&copy.repeat(2));
    fs::create_dir(root.join("pkg/node_modules")).unwrap();
    for result in [duplicate, run(copy)] {
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Overlapping package directory"));
    }
}

#[cfg(unix)]
#[test]
fn lifecycle_runner_preserves_hooks_and_validates_copy_only_packages() {
    let scripts = evaluate("[_JS_LAYOUT_SCRIPT, _JS_PACKAGE_BUILD_SCRIPT]");
    for scenario in ["hooks", "copy", "denied", "stale", "gyp", "bun"] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let source = path.join("source");
        fs::create_dir_all(&source).unwrap();
        let hook = "node -e 'const fs=require(\"fs\"); fs.appendFileSync(\"events\", process.env.npm_lifecycle_event+\"\\n\"); if(require(\"dep\")!==\"built\") process.exit(1)'";
        let manifest = json!({
            "name":"pkg", "version":"1.0.0",
            "scripts": if scenario == "copy" || scenario == "gyp" {
                json!({})
            } else {
                json!({"preinstall":hook,"install":hook,"postinstall":hook})
            }
        });
        fs::write(source.join("package.json"), manifest.to_string()).unwrap();
        if scenario == "gyp" {
            fs::write(source.join("binding.gyp"), "{}").unwrap();
        }
        let dependency = path.join("dependency");
        fs::create_dir_all(&dependency).unwrap();
        fs::write(
            dependency.join("package.json"),
            r#"{"name":"dep","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        fs::write(dependency.join("index.js"), "module.exports='built'").unwrap();
        fs::write(path.join("link.mjs"), scripts[0].as_str().unwrap()).unwrap();
        fs::write(path.join("build.mjs"), scripts[1].as_str().unwrap()).unwrap();
        let full = scenario == "hooks";
        let own_path = "node_modules/.pnpm/pkg/node_modules/pkg";
        let mut plan = format!("C\t{own_path}\tsource\n");
        if full {
            plan.push_str("C\tnode_modules/.pnpm/dep/node_modules/dep\tdependency\nL\tnode_modules/.pnpm/pkg/node_modules/dep\t../../dep/node_modules/dep\n");
        }
        fs::write(path.join("layout.tsv"), plan).unwrap();
        let output = path.join("packages/pkg");
        fs::write(
            path.join("build.json"),
            json!({"target":"test","own":{"pkg":{"path":own_path,"allowed":scenario != "denied" && scenario != "bun","honor_gypfile":true,"context":full,"has_install_script":full}},"outputs":{"pkg":output},"files":[],"confined":full,"unknown_policy":scenario == "bun"}).to_string(),
        )
        .unwrap();
        let result = std::process::Command::new("node")
            .current_dir(path)
            .env("HOME", path.join("home"))
            .args([
                "build.mjs",
                "build.json",
                "link.mjs",
                "layout.tsv",
                "work",
                "packages",
                "sh",
            ])
            .arg(path)
            .args(["tar", "packages.tar"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        match scenario {
            "hooks" | "copy" | "denied" => {
                assert!(result.status.success(), "{scenario}: {stderr}");
                assert!(output.join("package.json").is_file());
                if full {
                    assert_eq!(
                        fs::read_to_string(output.join("events")).unwrap(),
                        "preinstall\ninstall\npostinstall\n"
                    );
                    assert!(path.join("packages.tar").is_file());
                } else {
                    assert!(!output.join("events").exists());
                }
            }
            "stale" | "gyp" | "bun" => {
                assert!(!result.status.success(), "{scenario}");
                let message = match scenario {
                    "stale" => "javascript.lockfile_stale",
                    "gyp" => "javascript.implicit_node_gyp",
                    _ => "explicitly declare trustedDependencies",
                };
                assert!(stderr.contains(message), "{scenario}: {stderr}");
            }
            _ => unreachable!(),
        }
        assert!(!source.join("events").exists(), "immutable fetched source");
    }
}

fn solve(manifests: &Value, metadata: &Value, lock: &Value) -> Value {
    evaluate(&format!(
        "javascript_resolve_pnpm(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))",
        manifests.to_string(),
        metadata.to_string(),
        lock.to_string()
    ))
}

fn registry(versions: &[&str], latest: &str) -> Value {
    json!({"dist-tags": {"latest": latest}, "versions": versions.iter().map(|version| (
        version.to_string(), json!({"version": version, "dist": {"integrity": format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(version.as_bytes()))), "tarball": format!("https://example.test/pkg-{version}.tgz")}})
    )).collect::<serde_json::Map<_, _>>()})
}

fn solve_yarn(manifests: &Value, metadata: &Value, lock: &str) -> Value {
    evaluate(&format!(
        "javascript_resolve_yarn_classic(json_decode({:?}), json_decode({:?}), lock = {lock:?})",
        manifests.to_string(),
        metadata.to_string()
    ))
}

fn solve_npm(manifests: &Value, metadata: &Value, lock: &Value) -> Value {
    evaluate(&format!(
        "javascript_resolve_npm(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))",
        manifests.to_string(),
        metadata.to_string(),
        lock.to_string()
    ))
}

fn npm_lifecycle_targets(manifest: &Value, lock: &Value) -> Value {
    let ctx =
        json!({"files":{"package.json":manifest.to_string(),"package-lock.json":lock.to_string()}});
    let model = evaluate(&format!(
        "_js_read_npm(json_decode({:?}), {:?}, {{\"\":\"https://registry.npmjs.org/\"}}, (\"linux\",\"x64\"))",
        ctx.to_string(), lock.to_string()
    ));
    evaluate(&format!(
        "list(_js_lifecycle_targets(json_decode({:?}), json_decode({:?}), sorted(json_decode({:?})[\"nodes\"])))",
        ctx.to_string(), model.to_string(), model.to_string()
    ))
}

#[test]
fn npm_resolved_lifecycle_scripts_plan_contexts_for_fresh_and_upgraded_packages() {
    for hook in ["preinstall", "install", "postinstall"] {
        let manifest = json!({"name":"app","dependencies":{"esbuild":"0.25.0"}});
        let mut package = registry(&["0.24.0", "0.25.0"], "0.25.0");
        package["versions"]["0.25.0"]["scripts"] = json!({hook:"node install.js"});
        package["versions"]["0.25.0"]["dependencies"] = json!({"dep":"1.0.0"});
        let metadata = json!({"esbuild":package,"dep":registry(&["1.0.0"], "1.0.0")});
        for previous in [
            json!({}),
            json!({"lockfileVersion":3,"packages":{"":{},"node_modules/esbuild":{"version":"0.24.0","resolved":"https://example.test/old.tgz","integrity":"sha512-old"}}}),
        ] {
            let result = solve_npm(&json!({"":manifest}), &metadata, &previous);
            assert_eq!(result["status"], "resolved", "{result}");
            let lifecycle = npm_lifecycle_targets(&manifest, &result["lock"]);
            let target = lifecycle[0]
                .as_array()
                .unwrap()
                .iter()
                .find(|target| {
                    let own: Value =
                        serde_json::from_str(target["attrs"]["_own"].as_str().unwrap()).unwrap();
                    own.get("node_modules/esbuild").is_some()
                })
                .unwrap();
            let own: Value =
                serde_json::from_str(target["attrs"]["_own"].as_str().unwrap()).unwrap();
            assert_eq!(own["node_modules/esbuild"]["has_install_script"], true);
            assert_eq!(own["node_modules/esbuild"]["context"], true);
            let copies = target["attrs"]["_plan"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|line| line.as_str().unwrap().starts_with("C\t"))
                .count();
            assert_eq!(copies, 2, "{hook}, prior={previous}: {target}");
            assert_eq!(
                result["lock"]["packages"]["node_modules/esbuild"]["hasInstallScript"],
                true
            );
        }
    }
    for marker in [None, Some(false), Some(true)] {
        let manifest = json!({"dependencies":{"esbuild":"0.25.0"}});
        let mut metadata = registry(&["0.25.0"], "0.25.0");
        metadata["versions"]["0.25.0"]["scripts"] = json!({"postinstall":"node install.js"});
        let mut entry = json!({"version":"0.25.0","resolved":"https://example.test/retained.tgz","integrity":"sha512-retained"});
        if let Some(marker) = marker {
            entry["hasInstallScript"] = json!(marker);
        }
        let result = solve_npm(
            &json!({"":manifest}),
            &json!({"esbuild":metadata}),
            &json!({"lockfileVersion":3,"packages":{"node_modules/esbuild":entry}}),
        );
        assert_eq!(result["status"], "resolved", "{result}");
        assert_eq!(
            result["lock"]["packages"]["node_modules/esbuild"], entry,
            "retained metadata is authoritative"
        );
    }
}

#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)]
fn npm_mixed_lifecycle_component_rejects_each_packages_stale_marker() {
    let scripts = evaluate("[_JS_LAYOUT_SCRIPT, _JS_PACKAGE_BUILD_SCRIPT]");
    for (marker, has_hook) in [
        (None, true),
        (Some(false), true),
        (Some(true), true),
        (None, false),
        (Some(false), false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let manifest = json!({"dependencies":{"a":"1.0.0"}});
        let mut packages = json!({"":manifest});
        for (name, child) in [("a", "b"), ("b", "a")] {
            let mut entry = json!({"version":"1.0.0","resolved":format!("https://example.test/{name}.tgz"),"integrity":"sha512-YQ==","dependencies":{child:"1.0.0"}});
            if name == "a" || marker.is_some() {
                entry["hasInstallScript"] = json!(if name == "a" { true } else { marker.unwrap() });
            }
            packages[format!("node_modules/{name}")] = entry;
            fs::create_dir(path.join(name)).unwrap();
            let hooks = if name == "a" || has_hook {
                json!({"postinstall":"node -e 'const fs=require(\"fs\"); fs.writeFileSync(\"built\", \"yes\"); fs.appendFileSync(process.env.HOME+\"/events\", process.env.npm_package_name+\"\\n\")'"})
            } else {
                json!({})
            };
            fs::write(
                path.join(name).join("package.json"),
                json!({"name":name,"version":"1.0.0","scripts":hooks}).to_string(),
            )
            .unwrap();
        }
        let lifecycle =
            npm_lifecycle_targets(&manifest, &json!({"lockfileVersion":3,"packages":packages}));
        let targets = lifecycle[0].as_array().unwrap();
        assert_eq!(targets.len(), 1, "keep the SCC intact");
        let target = &targets[0];
        let own: Value = serde_json::from_str(target["attrs"]["_own"].as_str().unwrap()).unwrap();
        assert_eq!(own["node_modules/a"]["context"], true);
        assert_eq!(own["node_modules/b"]["context"], true);
        assert_eq!(own["node_modules/a"]["has_install_script"], true);
        assert_eq!(
            own["node_modules/b"]["has_install_script"],
            marker == Some(true)
        );
        let mut plan = String::new();
        for line in target["attrs"]["_plan"].as_array().unwrap() {
            let mut fields: Vec<_> = line.as_str().unwrap().split('\t').collect();
            if fields[0] == "C" {
                fields[2] = if fields[1].ends_with("/a") { "a" } else { "b" };
            }
            plan.push_str(&fields.join("\t"));
            plan.push('\n');
        }
        fs::write(path.join("layout.tsv"), plan).unwrap();
        fs::write(path.join("link.mjs"), scripts[0].as_str().unwrap()).unwrap();
        fs::write(path.join("build.mjs"), scripts[1].as_str().unwrap()).unwrap();
        fs::write(path.join("config.json"), json!({"target":"scc","own":own,"outputs":{"node_modules/a":"packages/a","node_modules/b":"packages/b"},"files":[],"confined":true,"unknown_policy":false}).to_string()).unwrap();
        let result = std::process::Command::new("node")
            .current_dir(path)
            .env("HOME", path.join("home"))
            .args([
                "build.mjs",
                "config.json",
                "link.mjs",
                "layout.tsv",
                "work",
                "packages",
                "sh",
            ])
            .arg(path)
            .args(["tar", "packages.tar"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        if marker == Some(true) || !has_hook {
            assert!(result.status.success(), "{stderr}");
            assert_eq!(
                fs::read_to_string(path.join("home/events")).unwrap(),
                if has_hook { "a\nb\n" } else { "a\n" }
            );
            for name in ["a", "b"] {
                let package = path.join("packages").join(name);
                assert!(package.join("package.json").is_file());
                if name == "a" || has_hook {
                    assert_eq!(fs::read_to_string(package.join("built")).unwrap(), "yes");
                } else {
                    assert!(!package.join("built").exists());
                }
            }
        } else {
            assert!(
                !result.status.success(),
                "missing/false marker must fail even with an SCC context"
            );
            assert!(
                stderr.contains("javascript.lockfile_stale") && stderr.contains("b@1.0.0"),
                "{stderr}"
            );
            assert!(
                !path.join("home/events").exists(),
                "validate all packages before executing any hooks"
            );
        }
    }
}

#[test]
fn berry_workspace_and_retained_alias_rules_match_native_semantics() {
    let mut foo = registry(&["1.0.0", "1.9.0", "2.0.0"], "2.0.0");
    foo["versions"]["1.0.0"]["dist"]["tarball"] =
        json!("https://registry.npmjs.org/foo/-/foo-1.0.0.tgz");
    let old = json!({"__metadata":{"version":10},"foo@npm:^1":{"version":"1.0.0","resolution":"foo@npm:1.0.0","checksum":"10c0/old","languageName":"node","linkType":"hard"}});
    let scenarios = [
        (
            json!({"":{"name":"root","dependencies":{"foo":"^1","alias":"npm:foo@1.0.0"}}}),
            old,
            "alias@npm:foo@1.0.0",
            "1.0.0",
        ),
        (
            json!({"":{"name":"root","dependencies":{"foo":"^1"}},"packages/other":{"name":"other","dependencies":{"alias":"npm:foo@^1"}}}),
            json!({"__metadata":{"version":10},"foo@npm:^1":{"version":"1.0.0","resolution":"foo@npm:1.0.0","checksum":"10c0/old","languageName":"node","linkType":"hard"}}),
            "alias@npm:foo@^1",
            "1.0.0",
        ),
        (
            json!({"":{"name":"root","dependencies":{"foo":"*"}},"packages/foo":{"name":"foo"}}),
            json!({}),
            "foo@npm:*",
            "2.0.0",
        ),
        (
            json!({"":{"name":"root","devDependencies":{"foo":"2.0.0"},"optionalDependencies":{"foo":"1.0.0"}}}),
            json!({}),
            "foo@npm:2.0.0",
            "2.0.0",
        ),
        (
            json!({"":{}}),
            json!({}),
            "root-workspace-0b6124@workspace:.",
            "0.0.0-use.local",
        ),
    ];
    let actual: Vec<_> = scenarios.iter().map(|(manifests, lock, descriptor, _)| {
        let result = evaluate(&format!("javascript_resolve_berry(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))", manifests.to_string(), json!({"foo":foo}).to_string(), lock.to_string()));
        if !lock.as_object().unwrap().is_empty() {
            assert_eq!(result["entries"][descriptor], lock["foo@npm:^1"], "a new alias must reuse the retained locator record");
        }
        (result["status"].clone(), result["entries"][descriptor]["version"].clone())
    }).collect();
    let expected: Vec<_> = scenarios
        .iter()
        .map(|(_, _, _, version)| (json!("resolved"), json!(version)))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn berry_aliases_use_transparent_workspace_resolution_before_registry_selection() {
    let manifests = json!({"":{"name":"root"},"packages/consumer":{"name":"consumer","dependencies":{"alias":"npm:foo@^1"}},"packages/foo":{"name":"foo","version":"1.0.0"}});
    for lock in [
        json!({}),
        json!({"__metadata":{"version":10},"foo@npm:^1":{"version":"0.0.0-use.local","resolution":"foo@workspace:packages/foo","languageName":"unknown","linkType":"soft"}}),
    ] {
        let result = evaluate(&format!("javascript_resolve_berry(json_decode({:?}), {{\"foo\":json_decode({:?})}}, lock = json_decode({:?}), active_members = [\"\",\"packages/consumer\"])", manifests.to_string(), registry(&["1.9.0"], "1.9.0").to_string(), lock.to_string()));
        assert_eq!(result["status"], "resolved", "{result}");
        assert_eq!(
            result["entries"]["alias@npm:foo@^1"]["resolution"],
            "foo@workspace:packages/foo"
        );
        assert!(result["archives"].as_object().unwrap().is_empty());
    }
}

#[test]
fn berry_retained_registry_pins_precede_newly_matching_workspaces() {
    let retained = json!({"version":"1.9.0","resolution":"foo@npm:1.9.0","checksum":"10c0/old","languageName":"node","linkType":"hard"});
    for (alias, spec, prior_descriptor) in [
        ("foo", "^1", "foo@npm:^1"),
        ("alias", "npm:foo@^1", "alias@npm:foo@^1"),
        ("alias", "npm:foo@^1", "foo@npm:^1"),
        ("alias", "npm:foo@1.9.0", "foo@npm:^1"),
    ] {
        let manifests = json!({"":{"name":"root","dependencies":{alias:spec}},"packages/foo":{"name":"foo","version":"1.0.0"}});
        let lock = json!({"__metadata":{"version":10},prior_descriptor:retained});
        let result = evaluate(&format!("javascript_resolve_berry(json_decode({:?}), {{\"foo\":json_decode({:?})}}, lock = json_decode({:?}))", manifests.to_string(), registry(&["1.0.0","1.9.0"], "1.9.0").to_string(), lock.to_string()));
        let descriptor = format!(
            "{alias}@{}",
            if spec.starts_with("npm:") {
                spec.to_owned()
            } else {
                format!("npm:{spec}")
            }
        );
        assert_eq!(result["status"], "resolved", "{result}");
        assert_eq!(
            result["entries"][&descriptor], retained,
            "{descriptor} must preserve its persistent registry locator"
        );
        assert!(result["archives"].get("foo@npm:1.9.0").is_some());
    }
    let manifests = json!({"":{"name":"root","dependencies":{"foo":"1.9.0"}},"packages/foo":{"name":"foo","version":"1.9.0"}});
    let lock = json!({"__metadata":{"version":10},"foo@npm:latest":retained,"foo@npm:1.9.0":{"version":"0.0.0-use.local","resolution":"foo@workspace:packages/foo","languageName":"unknown","linkType":"soft"}});
    let result = evaluate(&format!("javascript_resolve_berry(json_decode({:?}), {{\"foo\":json_decode({:?})}}, lock = json_decode({:?}))", manifests.to_string(), registry(&["1.0.0","1.9.0"], "1.9.0").to_string(), lock.to_string()));
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(
        result["entries"]["foo@npm:1.9.0"], retained,
        "a transient descriptor must not mask a persistent exact locator"
    );
}

#[test]
fn berry_resolution_preserves_native_descriptors_pins_and_workspace_entries() {
    let manifests = json!({"":{"name":"root","workspaces":["packages/*"],"dependencies":{"alias":"npm:real@^1","local":"workspace:*"}},"packages/local":{"name":"local","dependencies":{"child":"^1"}}});
    let metadata = json!({"real": registry(&["1.0.0", "1.8.0"], "1.0.0"), "child":registry(&["1.0.0", "1.5.0"], "1.0.0")});
    let old = json!({"__metadata":{"version":10,"cacheKey":"10c0"},"alias@npm:real@^1":{"version":"1.0.0","resolution":"real@npm:1.0.0","checksum":"10c0/old","languageName":"node","linkType":"hard","extra":"keep"}});
    let result = evaluate(&format!(
        "javascript_resolve_berry(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))",
        manifests.to_string(),
        metadata.to_string(),
        old.to_string()
    ));
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(
        result["entries"]["alias@npm:real@^1"],
        old["alias@npm:real@^1"]
    );
    assert_eq!(result["entries"]["child@npm:^1"]["version"], "1.5.0");
    assert_eq!(
        result["entries"]["local@workspace:*"]["resolution"],
        "local@workspace:packages/local"
    );
    assert_eq!(
        result["entries"]["root@workspace:."]["dependencies"]["alias"],
        "npm:real@^1"
    );
    assert_eq!(
        result["archives"]["real@npm:1.0.0"]["expected_checksum"],
        "10c0/old"
    );
    assert_eq!(
        result["archives"]["real@npm:1.0.0"]["url"],
        "https://registry.npmjs.org/real/-/real-1.0.0.tgz"
    );
}

#[test]
fn bun_resolution_preserves_native_tuples_and_workspace_nested_pins() {
    let manifests = json!({"":{"name":"root","workspaces":["packages/*"],"dependencies":{"alias":"npm:real@^1"}},"packages/a":{"name":"a","version":"1.0.0","dependencies":{"child":"^1"}},"packages/b":{"name":"b","version":"1.0.0","dependencies":{"a":"workspace:*","child":"^2"}}});
    let metadata = json!({"real":registry(&["1.0.0","1.8.0"],"1.8.0"),"child":registry(&["1.0.0","1.9.0","2.0.0"],"2.0.0")});
    let old = json!({"lockfileVersion":1,"configVersion":1,"extension":{"keep":true},"workspaces":{},"packages":{
        "alias":["real@1.0.0","https://old.example/real.tgz",{"extension":7},"sha512-old"],
        "a":["a@workspace:packages/a"],
        "a/child":["child@1.0.0","https://old.example/child.tgz",{},"sha512-child"]
    }});
    let expression = format!(
        "javascript_resolve_bun(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))",
        manifests.to_string(),
        metadata.to_string(),
        old.to_string()
    );
    let result = evaluate(&expression);
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(result["lock"]["lockfileVersion"], 1);
    assert_eq!(result["lock"]["extension"], old["extension"]);
    for key in ["alias", "a/child"] {
        assert_eq!(result["lock"]["packages"][key], old["packages"][key]);
    }
    assert_eq!(result["lock"]["packages"]["b/child"][0], "child@2.0.0");
    assert_eq!(
        result["lock"]["workspaces"]["packages/b"]["dependencies"]["a"],
        "workspace:*"
    );
    let replay = format!(
        "javascript_resolve_bun(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))",
        manifests.to_string(),
        metadata.to_string(),
        result["lock"].to_string()
    );
    assert_eq!(evaluate(&replay), result);
}

#[test]
fn bun_explicit_workspace_binding_cannot_be_shadowed_by_an_ancestor_registry_package() {
    let manifests = json!({"":{"name":"root","dependencies":{"b":"workspace:*"}},"packages/b":{"name":"b","version":"1.0.0","dependencies":{"local":"^2"}},"packages/b/c":{"name":"c","version":"1.0.0","dependencies":{"local":"workspace:*"}},"packages/local":{"name":"local","version":"1.0.0"}});
    let metadata = json!({"local":registry(&["2.0.0"],"2.0.0")});
    let result = evaluate(&format!("javascript_resolve_bun(json_decode({:?}), json_decode({:?}), active_members = [\"\",\"packages/b/c\"])", manifests.to_string(), metadata.to_string()));
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(result["lock"]["packages"]["b/local"][0], "local@2.0.0");
    assert_eq!(
        result["lock"]["packages"]["c/local"],
        json!(["local@workspace:packages/local"])
    );
    let model = evaluate(&format!("_js_read_bun({{\"files\":{{\"package.json\":{:?}}}}}, {:?}, {{\"\":\"https://example.test/\"}}, (\"linux\",\"x64\"))", manifests[""].to_string(), result["lockfile"].as_str().unwrap()));
    assert_eq!(
        model["importers"]["packages/b/c"]["deps"]["local"],
        "link:packages/local"
    );
}

#[test]
fn bun_workspace_routes_cannot_bypass_prerelease_policy() {
    for spec in [
        "^1.0.0-beta.1",
        "npm:local@^1.0.0-beta.1",
        "workspace:^1.0.0-beta.1",
    ] {
        let result = evaluate(&format!("javascript_resolve_bun({{\"\":{{\"dependencies\":{{\"local\":{spec:?}}}}},\"packages/local\":{{\"name\":\"local\",\"version\":\"1.0.0-beta.2\"}}}}, {{}})"));
        assert_eq!(
            result["code"], "javascript.bun_prerelease_policy",
            "{result}"
        );
    }
}

#[test]
fn bun_stable_ranges_allow_hyphens_in_build_metadata() {
    let metadata = json!({"x": registry(&["1.2.0"], "1.2.0")});
    for spec in ["^1.0.0+build-tag", ">=1.0.0+build-tag <2.0.0"] {
        let result = evaluate(&format!(
            "javascript_resolve_bun(json_decode({:?}), json_decode({:?}))",
            json!({"": {"dependencies": {"x": spec}}}).to_string(),
            metadata.to_string()
        ));
        assert_eq!(result["status"], "resolved", "{result}");
        assert_eq!(result["lock"]["packages"]["x"][0], "x@1.2.0");
    }
}

#[test]
fn bun_workspace_aliases_retain_links_and_root_tags_bind_locally() {
    for dependencies in [json!({"alias":"npm:local@^1"}), json!({"local":"latest"})] {
        let manifests = json!({"":{"name":"root","dependencies":dependencies},"packages/local":{"name":"local","version":"1.0.0"}});
        let old = json!({"lockfileVersion":2,"packages":{"local":["local@workspace:packages/local"],"alias":["local@workspace:packages/local"]}});
        let result = evaluate(&format!(
            "javascript_resolve_bun(json_decode({:?}), {{}}, lock = json_decode({:?}))",
            manifests.to_string(),
            old.to_string()
        ));
        assert_eq!(result["status"], "resolved", "{result}");
        let alias = dependencies.as_object().unwrap().keys().next().unwrap();
        assert_eq!(
            result["lock"]["packages"][alias],
            json!(["local@workspace:packages/local"])
        );
    }
    let manifests = json!({"":{},"packages/local":{"name":"local","version":"1.0.0"},"packages/b":{"name":"b","dependencies":{"local":"latest"}}});
    let result = evaluate(&format!(
        "javascript_resolve_bun(json_decode({:?}), json_decode({:?}))",
        manifests.to_string(),
        json!({"local":registry(&["2.0.0"],"2.0.0")}).to_string()
    ));
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(result["lock"]["packages"]["b/local"][0], "local@2.0.0");
}

#[test]
fn bun_update_rejects_extensions_bundles_and_retained_prerelease_ranges() {
    let metadata = json!({"x":registry(&["1.0.0","1.0.0-beta.2"],"1.0.0")});
    for (manifest, old) in [
        (
            json!({"dependencies":{"x":"1"},"packageExtensions":{"x@*":{"dependencies":{"y":"1"}}}}),
            json!({}),
        ),
        (
            json!({"dependencies":{"x":"1"}}),
            json!({"lockfileVersion":2,"packages":{"x":["x@1.0.0","https://example.test/x.tgz",{"bundled":true},"sha512-x"]}}),
        ),
        (
            json!({"dependencies":{"x":"^1.0.0-beta.1"}}),
            json!({"lockfileVersion":2,"packages":{"x":["x@1.0.0-beta.2","https://example.test/x.tgz",{},"sha512-x"]}}),
        ),
    ] {
        let result = evaluate(&format!("javascript_resolve_bun(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}))", json!({"":manifest}).to_string(), metadata.to_string(), old.to_string()));
        assert_eq!(result["status"], "conflict", "{result}");
    }
}

#[test]
fn bun_versionless_workspaces_link_and_empty_archive_urls_keep_registry_identity() {
    let manifests = json!({"":{"dependencies":{"local":"workspace:*","x":"1"}},"packages/local":{"name":"local"}});
    let old = json!({"lockfileVersion":2,"packages":{"x":["x@1.0.0","",{},"sha512-old"]}});
    let metadata = json!({"x":registry(&["1.0.0"],"1.0.0")});
    let expression = format!("javascript_resolve_bun(json_decode({:?}), json_decode({:?}), lock = json_decode({:?}), registries = {{\"\":\"https://native-registry.example/\"}})", manifests.to_string(), metadata.to_string(), old.to_string());
    let result = evaluate(&expression);
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(
        result["lock"]["packages"]["local"],
        json!(["local@workspace:packages/local"])
    );
    assert_eq!(result["lock"]["packages"]["x"], old["packages"]["x"]);
    assert!(result["lock"]["workspaces"]["packages/local"]
        .get("version")
        .is_none());
    let incompatible = evaluate("javascript_resolve_bun({\"\":{\"dependencies\":{\"local\":\"^0\"}},\"packages/local\":{\"name\":\"local\"}}, {})");
    assert_eq!(incompatible["status"], "conflict", "{incompatible}");
}

#[test]
#[ignore = "requires native Bun and Node on PATH"]
fn bun_selection_matches_native_tags_deprecation_and_engine_independence() {
    let mut base = registry(&["1.0.0", "1.9.0", "2.0.0", "3.0.0-beta.1"], "1.0.0");
    base["versions"]["1.0.0"]["engines"] = json!({"node":"<1"});
    let mut deprecated = base.clone();
    deprecated["versions"]["1.0.0"]["deprecated"] = json!("withdrawn");
    let mut prerelease = base.clone();
    prerelease["dist-tags"]["latest"] = json!("3.0.0-beta.1");
    let cases = json!([
        {"spec":"*","metadata":base}, {"spec":"^1","metadata":base},
        {"spec":"^1","metadata":deprecated}, {"spec":"1.0.0","metadata":deprecated},
        {"spec":"latest","metadata":deprecated}, {"spec":"*","metadata":prerelease},
        {"spec":"^1","metadata":prerelease}, {"spec":"3.0.0-beta.1","metadata":prerelease}
    ]);
    let script = r"
const http = require('http'), fs = require('fs'), os = require('os'), path = require('path'), {spawn} = require('child_process');
const cases = JSON.parse(process.argv[1]); let metadata;
const server = http.createServer((req,res) => {res.setHeader('Content-Type','application/json'); res.end(JSON.stringify(metadata))});
server.listen(0,'127.0.0.1',async () => {
  const results = [];
  try {
    for (const test of cases) {
      const root = fs.mkdtempSync(path.join(os.tmpdir(),'struo-bun-selection-'));
      try {
        metadata = {...test.metadata, name:'a'};
        fs.writeFileSync(path.join(root,'package.json'),JSON.stringify({dependencies:{a:test.spec}}));
        fs.writeFileSync(path.join(root,'.npmrc'),`registry=http://127.0.0.1:${server.address().port}/\n`);
        await new Promise((resolve,reject) => {
          const child=spawn('bun',['install','--lockfile-only','--ignore-scripts','--no-cache'],{cwd:root,env:{...process.env,HOME:root}});
          let output=''; child.stdout.on('data',d=>output+=d); child.stderr.on('data',d=>output+=d);
          child.on('error',reject); child.on('exit',code=>code===0?resolve():reject(Error(output)));
        });
        results.push(JSON.parse(fs.readFileSync(path.join(root,'bun.lock'),'utf8').replace(/,\s*([}\]])/g,'$1')).packages.a[0].slice(2));
      } finally { fs.rmSync(root,{recursive:true,force:true}); }
    }
    process.stdout.write(JSON.stringify(results));
  } catch(error) {console.error(error); process.exitCode=1;} finally {server.close();}
});
";
    let native = std::process::Command::new("node")
        .args(["-e", script])
        .arg(cases.to_string())
        .output()
        .unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let expected: Value = serde_json::from_slice(&native.stdout).unwrap();
    for (index, case) in cases.as_array().unwrap().iter().enumerate() {
        let expression = format!("javascript_resolve_bun({{\"\":{{\"dependencies\":{{\"a\":{:?}}}}}}}, {{\"a\":json_decode({:?})}})", case["spec"].as_str().unwrap(), case["metadata"].to_string());
        let result = evaluate(&expression);
        assert_eq!(result["status"], "resolved", "case {index}: {result}");
        assert_eq!(
            result["lock"]["packages"]["a"][0],
            format!("a@{}", expected[index].as_str().unwrap()),
            "case {index}: {result}"
        );
    }
}

#[test]
fn npm_resolution_preserves_native_paths_pins_and_independent_workspace_choices() {
    let manifests = json!({"":{"name":"root","version":"1.0.0","workspaces":["packages/*"],"dependencies":{"alias":"npm:real@^1"}},"packages/a":{"name":"a","version":"1.0.0","dependencies":{"child":"^1"}},"packages/b":{"name":"b","version":"1.0.0","dependencies":{"child":"^2"}}});
    assert_eq!(
        solve_npm(&manifests, &json!({}), &json!({})),
        json!({"status":"metadata","packages":["child","real"]})
    );
    let mut real = registry(&["1.0.0", "1.2.0"], "1.2.0");
    real["versions"]["1.0.0"]["dependencies"] = json!({"child":"^1"});
    real["versions"]["1.2.0"]["dependencies"] = json!({"child":"^2"});
    let metadata = json!({"real": real,"child":registry(&["1.1.0","1.8.0","2.0.0"],"2.0.0")});
    let old = json!({"lockfileVersion":3,"requires":true,"custom":{"preserve":true},"packages":{"":{"name":"root","dependencies":{"alias":"npm:real@^1"}},"node_modules/alias":{"name":"real","version":"1.0.0","resolved":"https://old.example/real.tgz","integrity":"sha512-old","dependencies":{"child":"^1"},"custom":7},"node_modules/child":{"version":"1.1.0","resolved":"https://old.example/child.tgz","integrity":"sha512-child"}}});
    let resolved = solve_npm(&manifests, &metadata, &old);
    assert_eq!(resolved["status"], "resolved", "{resolved}");
    let packages = &resolved["lock"]["packages"];
    assert_eq!(
        packages["node_modules/alias"],
        old["packages"]["node_modules/alias"]
    );
    assert_eq!(packages["node_modules/child"]["version"], "1.1.0");
    assert_eq!(
        packages["packages/b/node_modules/child"]["version"],
        "2.0.0"
    );
    assert_eq!(
        packages["node_modules/a"],
        json!({"resolved":"packages/a","link":true})
    );
    assert_eq!(resolved["lock"]["custom"], old["custom"]);
    assert_eq!(
        solve_npm(&manifests, &metadata, &resolved["lock"]),
        resolved
    );
}

#[test]
fn npm_resolution_never_treats_a_nameless_root_as_a_registry_instance() {
    let metadata = json!({"x":registry(&["1.0.0","1.9.0"],"1.9.0")});
    for (manifest, old, expected) in [
        (
            json!({"private":true,"version":"1.0.0","dependencies":{"x":"1.0.0"}}),
            json!({}),
            "1.0.0",
        ),
        (
            json!({"private":true,"version":"2.0.0","dependencies":{"x":"^1"}}),
            json!({"lockfileVersion":3,"packages":{"":{"version":"1.0.0"}}}),
            "1.9.0",
        ),
    ] {
        let result = solve_npm(&json!({"":manifest}), &metadata, &old);
        assert_eq!(result["status"], "resolved", "{result}");
        assert_eq!(
            result["lock"]["packages"]["node_modules/x"]["version"],
            expected
        );
    }
}

#[test]
fn npm_resolution_retains_nested_archive_pin_beside_equal_ancestor_version() {
    let manifests = json!({"":{"dependencies":{"a":"1","x":"1"}}});
    let mut metadata = json!({"a":registry(&["1.0.0"],"1.0.0"),"x":registry(&["1.0.0"],"1.0.0")});
    metadata["a"]["versions"]["1.0.0"]["dependencies"] = json!({"x":"1"});
    let old = json!({"lockfileVersion":3,"packages":{
        "node_modules/a":{"version":"1.0.0","resolved":"https://example.test/a.tgz","integrity":"sha512-a","dependencies":{"x":"1"}},
        "node_modules/x":{"version":"1.0.0","resolved":"https://mirror-one.example/x.tgz","integrity":"sha512-one"},
        "node_modules/a/node_modules/x":{"version":"1.0.0","resolved":"https://mirror-two.example/x.tgz","integrity":"sha512-two"}
    }});
    let resolved = solve_npm(&manifests, &metadata, &old);
    assert_eq!(resolved["status"], "resolved", "{resolved}");
    for path in ["node_modules/x", "node_modules/a/node_modules/x"] {
        assert_eq!(resolved["lock"]["packages"][path], old["packages"][path]);
    }
    assert_eq!(
        solve_npm(&manifests, &metadata, &resolved["lock"]),
        resolved
    );
}

#[test]
fn npm_selection_avoids_deprecated_latest_and_rejects_unimplemented_policies() {
    let manifests = json!({"":{"dependencies":{"a":"*"}}});
    let mut metadata = json!({"a": registry(&["1.0.0","1.9.0","2.0.0"],"2.0.0")});
    metadata["a"]["versions"]["2.0.0"]["deprecated"] = json!("withdrawn");
    let result = solve_npm(&manifests, &metadata, &json!({}));
    assert_eq!(
        result["lock"]["packages"]["node_modules/a"]["version"], "1.9.0",
        "{result}"
    );
    let peers = json!({"":{"dependencies":{"a":"1"},"peerDependencies":{"peer":"^1"}}});
    assert_eq!(
        solve_npm(&peers, &metadata, &json!({}))["code"],
        "javascript.npm_resolution_policy"
    );
    let accepted = json!({"":{"dependencies":{"a":"^2"},"acceptDependencies":{"a":"^1"}}});
    assert_eq!(
        solve_npm(&accepted, &metadata, &json!({}))["code"],
        "javascript.npm_resolution_policy"
    );
    assert_eq!(
        solve_npm(&manifests, &metadata, &json!({"lockfileVersion":2}))["code"],
        "javascript.lockfile_version"
    );
}

#[test]
#[ignore = "requires native npm-pick-manifest on NODE_PATH"]
fn npm_selection_matches_native_deprecation_engine_and_tag_preferences() {
    let mut metadata = registry(
        &["1.0.0", "1.9.0", "2.0.0", "3.0.0-beta.1", "3.0.0"],
        "2.0.0",
    );
    metadata["name"] = json!("a");
    metadata["versions"]["1.9.0"]["engines"] = json!({"node":">=30"});
    metadata["versions"]["2.0.0"]["deprecated"] = json!("withdrawn");
    metadata["versions"]["3.0.0"]["engines"] = json!({"node":">=30"});
    let mut cases = Vec::new();
    for latest in ["1.0.0", "2.0.0", "3.0.0-beta.1", "3.0.0"] {
        for spec in ["*", "^1", "^2", ">=1", "latest", "1.9.0"] {
            let mut current = metadata.clone();
            current["dist-tags"]["latest"] = json!(latest);
            cases.push(json!({"metadata":current,"spec":spec}));
        }
    }
    let native = std::process::Command::new("node").args(["-e", "const pick = require('npm-pick-manifest'); console.log(JSON.stringify(JSON.parse(process.argv[1]).map(c => pick(c.metadata, c.spec, {nodeVersion:'26.10.0'}).version)))"]).arg(serde_json::to_string(&cases).unwrap()).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let expected: Vec<String> = serde_json::from_slice(&native.stdout).unwrap();
    for (case, expected) in cases.iter().zip(expected) {
        let result = evaluate(&format!("javascript_resolve_npm({{\"\":{{\"dependencies\":{{\"a\":{:?}}}}}}}, {{\"a\":json_decode({:?})}}, node_version = \"26.10.0\")", case["spec"].as_str().unwrap(), case["metadata"].to_string()));
        assert_eq!(
            result["lock"]["packages"]["node_modules/a"]["version"], expected,
            "{case}: {result}"
        );
    }
}

#[test]
fn yarn_classic_selects_native_versions_and_preserves_descriptor_pins() {
    let manifests = json!({"": {"dependencies": {"a": "^1", "preview": "*"}}});
    let mut a = registry(&["1.1.0", "1.8.0", "2.0.0"], "2.0.0");
    a["versions"]["1.8.0"]["deprecated"] = json!("withdrawn");
    let metadata = json!({"a": a, "preview": registry(&["1.0.0", "2.0.0-beta.1"], "2.0.0-beta.1")});
    let resolved = solve_yarn(&manifests, &metadata, "");
    assert_eq!(resolved["status"], "resolved", "{resolved}");
    assert_eq!(resolved["entries"]["a@^1"]["fields"]["version"], "1.8.0");
    assert_eq!(
        resolved["entries"]["preview@*"]["fields"]["version"],
        "1.0.0"
    );
    let prior = "# yarn lockfile v1\n\n\"a@^1\":\n  version \"1.1.0\"\n  resolved \"https://example.test/pkg-1.1.0.tgz\"\n  integrity \"sha512-old\"\n  custom \"escaped\\\"value\"\n  customFlag true\n  customCount 7\n  customMap:\n";
    let pinned = solve_yarn(&manifests, &metadata, prior);
    assert_eq!(pinned["entries"]["a@^1"]["fields"]["version"], "1.1.0");
    assert_eq!(
        pinned["entries"]["a@^1"]["fields"]["custom"],
        "escaped\"value"
    );
    assert_eq!(pinned["entries"]["a@^1"]["fields"]["customFlag"], true);
    assert_eq!(pinned["entries"]["a@^1"]["fields"]["customCount"], 7);
    assert_eq!(
        pinned["entries"]["a@^1"]["fields"]["integrity"],
        "sha512-old"
    );
    assert_eq!(
        pinned,
        solve_yarn(&manifests, &metadata, pinned["lockfile"].as_str().unwrap())
    );
    let mut latest = metadata;
    latest["a"]["dist-tags"]["latest"] = json!("1.1.0");
    assert_eq!(
        solve_yarn(&manifests, &latest, "")["entries"]["a@^1"]["fields"]["version"],
        "1.1.0"
    );
    latest["a"]["versions"]
        .as_object_mut()
        .unwrap()
        .remove("1.1.0");
    let missing_pin = solve_yarn(&manifests, &latest, prior);
    assert_eq!(missing_pin["code"], "javascript.locked_metadata_missing");
    assert!(missing_pin.get("lockfile").is_none());
}

#[test]
fn yarn_classic_normalizes_dependency_collisions_and_rejects_hidden_policies() {
    let metadata = json!({"a": registry(&["1.0.0", "2.0.0"], "2.0.0")});
    for member in ["", "packages/app"] {
        for (duplicate, range) in [("devDependencies", "^2"), ("optionalDependencies", "*")] {
            let mut manifests = json!({"": {"private": true, "workspaces": ["packages/*"]}});
            manifests[member] =
                json!({"name":"app", "dependencies":{"a":"^1"}, (duplicate): {"a":range}});
            let resolved = solve_yarn(&manifests, &metadata, "");
            assert_eq!(resolved["status"], "resolved", "{resolved}");
            assert_eq!(resolved["entries"]["a@^1"]["fields"]["version"], "1.0.0");
            assert_eq!(resolved["entries"].as_object().unwrap().len(), 1);
        }
    }
    let root = json!({"": {"private":true, "workspaces":{"packages":["packages/*"],"nohoist":["**/a"]}}, "packages/app":{"name":"app","dependencies":{"a":"1"}}});
    assert_eq!(
        solve_yarn(&root, &metadata, "")["code"],
        "javascript.resolution_configuration"
    );
    let mut metadata = metadata;
    metadata["a"]["versions"]["2.0.0"]["flat"] = json!(true);
    assert_eq!(
        solve_yarn(&json!({"": {"dependencies":{"a":"*"}}}), &metadata, "")["code"],
        "javascript.resolution_configuration"
    );
}

#[test]
fn yarn_classic_rounds_include_aliases_transitives_and_native_workspace_ranges() {
    let manifests = json!({"": {"private": true, "workspaces": ["packages/*"], "dependencies": {"alias": "npm:real@^1", "local": "^2"}}, "packages/local": {"name": "local", "version": "2.1.0", "dependencies": {"child": "~3.0"}}});
    assert_eq!(
        solve_yarn(&manifests, &json!({}), ""),
        json!({"status": "metadata", "packages": ["child", "real"]})
    );
    let mut real = registry(&["1.0.0"], "1.0.0");
    real["versions"]["1.0.0"]["dependencies"] = json!({"child": "~3.0"});
    let metadata = json!({"real": real, "child": registry(&["3.0.1", "3.1.0"], "3.1.0")});
    let resolved = solve_yarn(&manifests, &metadata, "");
    assert_eq!(resolved["status"], "resolved", "{resolved}");
    assert_eq!(resolved["entries"].as_object().unwrap().len(), 2);
    assert_eq!(
        resolved["entries"]["alias@npm:real@^1"]["dependencies"]["child"],
        "~3.0"
    );
    assert_eq!(
        resolved["entries"]["child@~3.0"]["fields"]["version"],
        "3.0.1"
    );
    let mut changed_metadata = metadata.clone();
    changed_metadata["real"]["versions"]["1.0.0"]["dependencies"] = json!({"missing": "^9"});
    assert_eq!(
        solve_yarn(
            &manifests,
            &changed_metadata,
            resolved["lockfile"].as_str().unwrap()
        )["entries"],
        resolved["entries"],
        "a retained lock entry owns its child ranges, not mutable registry metadata"
    );
    let mut unsupported = manifests;
    unsupported[""]["resolutions"] = json!({"child": "3.1.0"});
    assert_eq!(
        solve_yarn(&unsupported, &metadata, "")["code"],
        "javascript.resolution_configuration"
    );
}

#[test]
fn version_selection_obeys_npm_ranges_and_pnpm_preferences() {
    let metadata = registry(
        &["1.2.0", "1.9.0", "2.0.0-beta.2", "2.0.0-beta.11", "2.0.0"],
        "1.2.0",
    );
    for (range, locked, expected) in [
        ("^1.0.0", "", Some("1.2.0")),
        ("^1.0.0", "1.9.0", Some("1.9.0")),
        (">=2.0.0-beta.2 <2.0.0", "", Some("2.0.0-beta.11")),
        (">1.9 <2.0.0", "", None),
        ("1.2 - 1.9", "", Some("1.2.0")),
        ("^0.0.1", "", None),
    ] {
        let result = evaluate(&format!(
            "javascript_select_version(json_decode({:?}), {range:?}, locked = {locked:?})",
            metadata.to_string()
        ));
        assert_eq!(result.as_str(), expected, "{range}, locked={locked}");
    }
    let mut deprecated = registry(&["1.1.0", "1.8.0", "2.0.0"], "2.0.0");
    deprecated["versions"]["1.8.0"]["deprecated"] = json!("withdrawn");
    assert_eq!(
        evaluate(&format!(
            "javascript_select_version(json_decode({:?}), '^1')",
            deprecated.to_string()
        )),
        "1.1.0"
    );
}

#[test]
fn resolution_requests_metadata_without_publishing_provisional_locks() {
    let manifests = json!({"": {"name": "root", "dependencies": {"a": "^1"}}});
    let first = solve(&manifests, &json!({}), &Value::Null);
    assert_eq!(first, json!({"status": "metadata", "packages": ["a"]}));
    let mut a = registry(&["1.0.0"], "1.0.0");
    a["versions"]["1.0.0"]["dependencies"] = json!({"b": "~2.1"});
    let second = solve(&manifests, &json!({"a": a}), &Value::Null);
    assert_eq!(second, json!({"status": "metadata", "packages": ["b"]}));
    let complete = solve(
        &manifests,
        &json!({"a": a, "b": registry(&["2.1.0", "2.2.0"], "2.2.0")}),
        &Value::Null,
    );
    assert_eq!(complete["status"], "resolved");
    assert_eq!(
        complete["lock"]["snapshots"]["a@1.0.0"]["dependencies"]["b"],
        "2.1.0"
    );
}

#[test]
fn pnpm_peer_contexts_are_distinct_from_archive_identity() {
    let manifests = json!({
        "": {"name": "root", "dependencies": {"plugin": "1.0.0", "react": "18.0.0"}},
        "legacy": {"name": "legacy", "dependencies": {"plugin": "1.0.0", "react": "17.0.0"}}
    });
    let mut plugin = registry(&["1.0.0"], "1.0.0");
    plugin["versions"]["1.0.0"]["peerDependencies"] = json!({"react": ">=17 <19"});
    let metadata = json!({"plugin": plugin, "react": registry(&["17.0.0", "18.0.0"], "18.0.0")});
    let result = solve(&manifests, &metadata, &Value::Null);
    assert_eq!(result["status"], "resolved", "{result}");
    assert_eq!(result["lock"]["packages"].as_object().unwrap().len(), 3);
    for version in ["17.0.0", "18.0.0"] {
        assert_eq!(
            result["lock"]["snapshots"][format!("plugin@1.0.0(react@{version})")]["dependencies"]
                ["react"],
            version
        );
    }
    let mut incompatible = metadata;
    incompatible["plugin"]["versions"]["1.0.0"]["peerDependencies"]["react"] = json!("^18");
    let result = solve(&manifests, &incompatible, &Value::Null);
    assert_eq!(result["status"], "conflict");
    assert_eq!(result["code"], "javascript.peer_conflict");
    assert!(result.get("lock").is_none());
}

#[test]
fn pnpm_lock_encoding_preserves_native_fields_and_prior_pins() {
    let manifests = json!({"": {"name": "root", "dependencies": {"a": "^1"}}, "packages/local": {"name": "local", "version": "1.0.0"}});
    let mut manifests = manifests;
    manifests[""]["devDependencies"] = json!({"local": "workspace:*"});
    let metadata = json!({"a": registry(&["1.0.0", "1.5.0"], "1.5.0")});
    let old = json!({"lockfileVersion": "9.0", "settings": {"autoInstallPeers": true, "excludeLinksFromLockfile": false, "custom": "retained"}, "customRoot": {"marker": "keep"}, "importers": {".": {"dependencies": {"a": {"specifier": "^1", "version": "1.0.0"}}, "customImporter": "keep"}}, "packages": {"a@1.0.0": {"customPackage": "keep", "resolution": {"integrity": metadata["a"]["versions"]["1.0.0"]["dist"]["integrity"], "customResolution": "keep"}}}, "snapshots": {"a@1.0.0": {"optional": true, "customSnapshot": "keep"}}});
    let result = solve(&manifests, &metadata, &old);
    assert_eq!(result["status"], "resolved", "{result}");
    let lock: serde_yaml::Value =
        serde_yaml::from_str(result["lockfile"].as_str().unwrap()).unwrap();
    assert_eq!(lock["customRoot"]["marker"], "keep");
    assert_eq!(lock["settings"]["custom"], "retained");
    assert_eq!(lock["importers"]["."]["customImporter"], "keep");
    assert_eq!(lock["packages"]["a@1.0.0"]["customPackage"], "keep");
    assert_eq!(
        lock["packages"]["a@1.0.0"]["resolution"]["customResolution"],
        "keep"
    );
    assert!(lock["packages"]["a@1.0.0"]["resolution"]
        .get("tarball")
        .is_none());
    assert_eq!(lock["snapshots"]["a@1.0.0"]["customSnapshot"], "keep");
    assert!(lock["snapshots"]["a@1.0.0"].get("optional").is_none());
    assert_eq!(
        lock["importers"]["."]["dependencies"]["a"]["version"],
        "1.0.0"
    );
    assert_eq!(
        lock["importers"]["."]["devDependencies"]["local"]["version"],
        "link:packages/local"
    );
    assert_eq!(
        result,
        solve(
            &manifests,
            &json!({"a": registry(&["1.0.0", "1.5.0"], "1.5.0")}),
            &result["lock"]
        )
    );
}

#[test]
fn workspace_peers_use_root_providers_unless_the_member_overrides_them() {
    let mut plugin = registry(&["1.0.0"], "1.0.0");
    plugin["versions"]["1.0.0"]["peerDependencies"] = json!({"react": ">=17 <19"});
    for optional in [false, true] {
        plugin["versions"]["1.0.0"]["peerDependenciesMeta"] =
            json!({"react": {"optional": optional}});
        for local in [false, true] {
            let mut manifests = json!({"": {"dependencies": {"react": "18.0.0"}}, "packages/app": {"name": "app", "dependencies": {"plugin": "1.0.0"}}});
            if local {
                manifests["packages/app"]["dependencies"]["react"] = json!("17.0.0");
            }
            let result = solve(
                &manifests,
                &json!({"plugin": plugin, "react": registry(&["17.0.0", "18.0.0"], "18.0.0")}),
                &Value::Null,
            );
            assert_eq!(
                result["status"], "resolved",
                "optional={optional}, local={local}: {result}"
            );
            let expected = if local {
                "1.0.0(react@17.0.0)"
            } else {
                "1.0.0(react@18.0.0)"
            };
            assert_eq!(
                result["lock"]["importers"]["packages/app"]["dependencies"]["plugin"]["version"],
                expected
            );
        }
    }
}

#[test]
fn peer_provider_identity_includes_aliases_and_rejects_unsettled_contexts() {
    let manifests = json!({"": {"dependencies": {"plugin": "1.0.0", "x": "npm:foo@1.0.0"}}, "other": {"dependencies": {"plugin": "1.0.0", "x": "npm:bar@1.0.0"}}});
    let mut plugin = registry(&["1.0.0"], "1.0.0");
    plugin["versions"]["1.0.0"]["peerDependencies"] = json!({"x": "*"});
    let metadata = json!({"plugin": plugin, "foo": registry(&["1.0.0"], "1.0.0"), "bar": registry(&["1.0.0"], "1.0.0")});
    let result = solve(&manifests, &metadata, &Value::Null);
    assert_eq!(result["status"], "resolved", "{result}");
    for name in ["foo", "bar"] {
        assert_eq!(
            result["lock"]["snapshots"][format!("plugin@1.0.0({name}@1.0.0)")]["dependencies"]["x"],
            format!("{name}@1.0.0")
        );
    }
    let mut ambiguous = metadata;
    ambiguous["plugin"]["versions"]["1.0.0"]["peerDependencies"] = json!({"x": "*", "y": "*"});
    for (x, y) in [("foo", "bar"), ("bar", "foo")] {
        let manifests = json!({"": {}, "member": {"dependencies": {"plugin": "1.0.0", "x": format!("npm:{x}@1.0.0"), "y": format!("npm:{y}@1.0.0")}}});
        let result = solve(&manifests, &ambiguous, &Value::Null);
        assert_eq!(result["status"], "conflict", "{result}");
        assert_eq!(result["code"], "javascript.peer_context");
        assert!(result.get("lock").is_none());
    }
    let manifests = json!({"": {"dependencies": {"p": "1.0.0", "q": "1.0.0", "react": "17.0.0"}}, "other": {"dependencies": {"p": "1.0.0", "q": "1.0.0", "react": "18.0.0"}}});
    let mut p = registry(&["1.0.0"], "1.0.0");
    p["versions"]["1.0.0"]["peerDependencies"] = json!({"q": "*"});
    let mut q = registry(&["1.0.0"], "1.0.0");
    q["versions"]["1.0.0"]["dependencies"] = json!({"r": "1.0.0"});
    let mut r = registry(&["1.0.0"], "1.0.0");
    r["versions"]["1.0.0"]["peerDependencies"] = json!({"react": "*"});
    let result = solve(
        &manifests,
        &json!({"p": p, "q": q, "r": r, "react": registry(&["17.0.0", "18.0.0"], "18.0.0")}),
        &Value::Null,
    );
    assert_eq!(result["status"], "conflict");
    assert_eq!(result["code"], "javascript.peer_context");
    assert!(result.get("lock").is_none());
}

#[test]
fn prior_integrity_and_unsupported_lock_policies_cannot_change_silently() {
    let manifests = json!({"": {"dependencies": {"a": "1.0.0"}}});
    let mut metadata = json!({"a": registry(&["1.0.0"], "1.0.0")});
    let previous = solve(&manifests, &metadata, &Value::Null);
    metadata["a"]["versions"]["1.0.0"]["dist"]["integrity"] = json!("sha512-different-content");
    let result = solve(&manifests, &metadata, &previous["lock"]);
    assert_eq!(result["status"], "conflict");
    assert_eq!(result["code"], "javascript.integrity_changed");
    assert!(result.get("lock").is_none());
    for (setting, value) in [
        ("excludeLinksFromLockfile", true),
        ("autoInstallPeers", false),
    ] {
        let mut lock = previous["lock"].clone();
        lock["settings"][setting] = json!(value);
        let result = solve(&manifests, &metadata, &lock);
        assert_eq!(result["status"], "conflict", "{setting}: {result}");
        assert_eq!(result["code"], "javascript.resolution_configuration");
    }
}

#[test]
fn optional_reachability_propagates_and_required_paths_upgrade_it() {
    let mut a = registry(&["1.0.0"], "1.0.0");
    a["versions"]["1.0.0"]["dependencies"] = json!({"b": "1.0.0"});
    a["versions"]["1.0.0"]["os"] = json!(["darwin"]);
    let metadata = json!({"a": a, "b": registry(&["1.0.0"], "1.0.0")});
    let mut manifests = json!({"": {"optionalDependencies": {"a": "1.0.0"}}});
    let result = solve(&manifests, &metadata, &Value::Null);
    for name in ["a", "b"] {
        assert_eq!(
            result["lock"]["snapshots"][format!("{name}@1.0.0")]["optional"],
            true
        );
    }
    manifests["other"] = json!({"dependencies": {"a": "1.0.0"}});
    let result = solve(&manifests, &metadata, &Value::Null);
    for name in ["a", "b"] {
        assert!(result["lock"]["snapshots"][format!("{name}@1.0.0")]
            .get("optional")
            .is_none());
    }
}

#[test]
fn contextual_parent_pins_are_preserved_or_conflicts_are_explicit() {
    let manifests = json!({"": {"dependencies": {"a": "1.0.0", "react": "18.0.0"}}});
    let mut a = registry(&["1.0.0"], "1.0.0");
    a["versions"]["1.0.0"]["dependencies"] = json!({"b": "^1"});
    a["versions"]["1.0.0"]["peerDependencies"] = json!({"react": "*"});
    let metadata = json!({"a": a, "b": registry(&["1.0.0", "1.5.0"], "1.5.0"), "react": registry(&["18.0.0"], "18.0.0")});
    let mut old = json!({"lockfileVersion": "9.0", "snapshots": {"a@1.0.0(react@18.0.0)": {"dependencies": {"b": "1.0.0", "react": "18.0.0"}}}});
    let result = solve(&manifests, &metadata, &old);
    assert_eq!(
        result["lock"]["snapshots"]["a@1.0.0(react@18.0.0)"]["dependencies"]["b"],
        "1.0.0"
    );
    old["snapshots"]["a@1.0.0(react@17.0.0)"] =
        json!({"dependencies": {"b": "1.5.0", "react": "17.0.0"}});
    let result = solve(&manifests, &metadata, &old);
    assert_eq!(result["status"], "conflict");
    assert_eq!(result["code"], "javascript.contextual_pins");
    assert!(result.get("lock").is_none());
    let latest = registry(&["1.0.0", "2.0.0-beta.1"], "2.0.0-beta.1");
    assert_eq!(
        evaluate(&format!(
            "javascript_select_version(json_decode({:?}), '*')",
            latest.to_string()
        )),
        "2.0.0-beta.1"
    );
}

#[test]
#[ignore = "requires native pnpm on PATH; runs frozen and offline"]
fn native_pnpm_accepts_starlark_written_peer_and_workspace_locks() {
    let manifests = json!({
        "": {"name": "root", "dependencies": {"plugin": "1.0.0", "react": "18.0.0", "local": "workspace:*"}},
        "packages/local": {"name": "local", "version": "1.0.0", "dependencies": {"plugin": "1.0.0", "react": "17.0.0"}}
    });
    let mut plugin = registry(&["1.0.0"], "1.0.0");
    plugin["versions"]["1.0.0"]["peerDependencies"] = json!({"react": ">=17 <19"});
    let result = solve(
        &manifests,
        &json!({"plugin": plugin, "react": registry(&["17.0.0", "18.0.0"], "18.0.0")}),
        &Value::Null,
    );
    assert_eq!(result["status"], "resolved", "{result}");
    let root = tempfile::tempdir().unwrap();
    for (member, manifest) in manifests.as_object().unwrap() {
        let directory = root.path().join(member);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("package.json"), manifest.to_string()).unwrap();
    }
    fs::write(
        root.path().join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )
    .unwrap();
    fs::write(
        root.path().join("pnpm-lock.yaml"),
        result["lockfile"].as_str().unwrap(),
    )
    .unwrap();
    let output = std::process::Command::new("pnpm")
        .current_dir(root.path())
        .args([
            "install",
            "--lockfile-only",
            "--frozen-lockfile",
            "--ignore-scripts",
            "--offline",
        ])
        .env("CI", "true")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let after: Value =
        serde_yaml::from_str(&fs::read_to_string(root.path().join("pnpm-lock.yaml")).unwrap())
            .unwrap();
    assert_eq!(
        after, result["lock"],
        "native frozen install must preserve graph and lock bytes' meaning"
    );
    fs::write(
        root.path().join("struo.star"),
        r#"javascript_dependencies(
    name = "dependencies",
)
"#,
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
    for target in graph {
        assert!(
            target.diagnostics.is_empty(),
            "{}: {:?}",
            target.label.id,
            target.diagnostics
        );
    }
}

#[test]
#[ignore = "requires Node and node-semver; NODE_PATH may point at pnpm's bundled dependencies"]
fn version_ranges_match_native_node_semver() {
    let versions = [
        "0.0.0",
        "0.0.1",
        "0.1.0",
        "1.0.0",
        "1.2.0",
        "1.2.3-alpha.2",
        "1.2.3-alpha.11",
        "1.2.3",
        "1.2.3+build.4",
        "1.3.0-alpha.1",
        "1.3.0",
        "2.0.0-alpha.1",
        "2.0.0",
    ];
    let ranges = [
        "",
        "*",
        "^0",
        "^0.0",
        "^0.0.1",
        "^0.1",
        "^1.2.3",
        "~1",
        "~1.2",
        "~1.2.3",
        "1",
        "1.2.x",
        ">1.2",
        "<=1.2",
        "<1.2",
        ">=1.2",
        "1.2 - 1.3",
        "1.2.3 - 2",
        ">=1.2.3-alpha.2 <1.3",
        ">=1.2.3-alpha.2 <2",
        "1 || >=2",
        ">= 1.2.3",
        "~>1.2",
        "=v1.2.3",
        ">*",
        "<=*",
        "1.*.3",
    ];
    let mut cases = Vec::new();
    for version in versions {
        for range in ranges {
            cases.push(json!([version, range]));
        }
    }
    let output = std::process::Command::new("node")
        .args(["-e", "const semver = require('semver'); console.log(JSON.stringify(JSON.parse(process.argv[1]).map(([v,r]) => semver.satisfies(v,r))));", &serde_json::to_string(&cases).unwrap()])
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Vec<bool> = serde_json::from_slice(&output.stdout).unwrap();
    let actual = evaluate(&format!("[javascript_select_version({{\"versions\": {{pair[0]: {{}}}}}}, pair[1]) != None for pair in json_decode({:?})]", serde_json::to_string(&cases).unwrap()));
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(actual[index], json!(expected[index]), "{case}");
    }
}

#[test]
#[ignore = "requires Yarn Classic 1.22.22 as a Node module on NODE_PATH"]
fn yarn_selection_and_normalization_match_native_yarn() {
    let mut metadata = registry(&["1.1.0", "1.8.0", "2.0.0-beta.1", "2.0.0"], "2.0.0");
    metadata["versions"]["1.8.0"]["deprecated"] = json!("withdrawn");
    let mut cases = Vec::new();
    for latest in ["1.1.0", "2.0.0", "2.0.0-beta.1"] {
        metadata["dist-tags"]["latest"] = json!(latest);
        for manifest in [
            json!({"dependencies":{"a":"^1"}}),
            json!({"dependencies":{"a":"*"}}),
            json!({"dependencies":{"a":"^1"},"devDependencies":{"a":"^2"}}),
            json!({"dependencies":{"a":"^1"},"optionalDependencies":{"a":"*"}}),
        ] {
            cases.push(json!({"manifest":manifest,"metadata":metadata}));
        }
    }
    let script = r"
const fs = require('node:fs'), path = require('node:path'), Module = require('node:module'), assert = require('node:assert/strict');
const filename = require.resolve('yarn/lib/cli.js');
assert.equal(require('yarn/package.json').version, '1.22.22');
const source = fs.readFileSync(filename, 'utf8'), entry = 'return __webpack_require__(__webpack_require__.s = 504);';
assert.equal(source.split(entry).length, 2);
const loaded = new Module(filename, module);
loaded.filename = filename; loaded.paths = Module._nodeModulePaths(path.dirname(filename));
loaded._compile(source.replace(entry, 'return __webpack_require__;'), filename);
const nativeRequire = loaded.exports;
const nativeModule = marker => {
  const matches = nativeRequire.m.flatMap((factory, index) => factory.toString().includes(marker) ? [index] : []);
  assert.equal(matches.length, 1); return nativeRequire(matches[0]);
};
const {cleanDependencies} = nativeModule('function cleanDependencies(info, isRoot');
const Resolver = nativeModule('NpmResolver.findVersionInRegistryResponse =').default;
const Constraints = nativeModule('PackageConstraintResolver.prototype.reduce =').default;
const reporter = {lang: (...args) => args.join(' ')}, config = {looseSemver:false, nonInteractive:true, reporter};
const constraints = new Constraints(config, reporter);
config.resolveConstraints = (versions, range) => constraints.reduce(versions, range);
(async () => {
  const results = [];
  for (const {manifest, metadata} of JSON.parse(process.argv[1])) {
    cleanDependencies(manifest, true, reporter, () => {});
    const fields = Object.fromEntries(['dependencies','devDependencies','optionalDependencies'].map(key => [key, manifest[key] || {}]));
    const ranges = {...fields.dependencies, ...fields.devDependencies, ...fields.optionalDependencies};
    const version = (await Resolver.findVersionInRegistryResponse(config, 'a', ranges.a, metadata)).version;
    results.push({fields, version});
  }
  console.log(JSON.stringify(results));
})().catch(error => { console.error(error); process.exitCode = 1; });
";
    let output = std::process::Command::new("node")
        .args(["-e", script, &serde_json::to_string(&cases).unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    for (case, expected) in cases.iter().zip(expected) {
        let result = solve_yarn(
            &json!({"":case["manifest"]}),
            &json!({"a":case["metadata"]}),
            "",
        );
        assert_eq!(result["status"], "resolved", "{case}: {result}");
        for field in ["dependencies", "devDependencies", "optionalDependencies"] {
            assert_eq!(
                result["members"][""][field], expected["fields"][field],
                "{case}"
            );
        }
        assert_eq!(
            result["entries"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()["fields"]["version"],
            expected["version"],
            "{case}"
        );
    }
}
