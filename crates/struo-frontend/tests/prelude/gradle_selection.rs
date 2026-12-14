use std::fmt::Write as _;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::gradle_dependencies::{eval, resolve};

#[test]
fn gradle_empty_configuration_needs_no_artifact_trust_but_keeps_lock_validation() {
    let attrs = json!({"metadata_mode": "repository", "metadata_refresh": "empty-v1", "lock_mode": "update", "requirements": {"compileClasspath": []}, "configuration_attributes": {"compileClasspath": {"org.gradle.usage": "java-api"}}});
    let ctx =
        json!({"label": {"package": "", "name": "deps", "id": "deps"}, "files": {}, "attr": attrs});
    let run = |ctx: &Value| {
        eval(&format!(
            "_gradle_dependencies_resolver(json_decode({}))",
            Value::from(ctx.to_string())
        ))
    };
    let result = run(&ctx).unwrap();
    assert_eq!(result["output"]["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        result["output"]["targets"][0]["attrs"]["_dependency_inventory"]["resolver_family"],
        "gradle.v1"
    );
    assert_eq!(
        result["output"]["targets"][0]["attrs"]["_affected_srcs"],
        json!([])
    );
    let mut locked = ctx.clone();
    locked["attr"]["lock_mode"] = json!("locked");
    assert!(run(&locked)
        .unwrap_err()
        .contains("gradle_lockfile_missing"));
    let mut external = ctx;
    external["attr"]["requirements"]["compileClasspath"] = json!(["g:lib:1"]);
    assert!(run(&external)
        .unwrap_err()
        .contains("gradle_verification_metadata_missing"));
}

fn metadata(name: &str, version: &str, dependencies: &[(&str, &str)]) -> Value {
    json!({
        "formatVersion": "1.1",
        "component": {"group": "g", "module": name, "version": version},
        "variants": [{
            "name": "runtimeElements",
            "attributes": {"org.gradle.usage": "java-runtime"},
            "dependencies": dependencies.iter().map(|(name, version)| json!({
                "group": "g", "module": name, "version": {"requires": version}
            })).collect::<Vec<_>>(),
            "files": [{"name": format!("{name}-{version}.jar"), "url": format!("{name}-{version}.jar")}]
        }]
    })
}

pub(super) fn module_source(module: &Value) -> String {
    let mut fields = module.clone();
    let version = fields
        .as_object_mut()
        .unwrap()
        .remove("formatVersion")
        .unwrap();
    format!("{{\"formatVersion\":{version},{}", &fields.to_string()[1..])
}

fn selection(modules: &[Value], requirements: &Value, extra: &Value) -> Result<Value, String> {
    selection_with_inputs(modules, requirements, extra, &[])
}

pub(super) fn selection_with_inputs(
    modules: &[Value],
    requirements: &Value,
    extra: &Value,
    inputs: &[(&str, &str)],
) -> Result<Value, String> {
    let mut paths = serde_json::Map::new();
    let mut files = vec![];
    let mut verification = String::from("<verification-metadata><components>");
    for module in modules {
        let component = &module["component"];
        let name = component["module"].as_str().unwrap();
        let version = component["version"].as_str().unwrap();
        let path = format!("metadata/{name}-{version}.module");
        paths.insert(format!("g:{name}:{version}"), Value::from(path.clone()));
        files.push((path, module_source(module)));
        write!(
            verification,
            "<component group=\"g\" name=\"{name}\" version=\"{version}\">"
        )
        .unwrap();
        write!(
            verification,
            "<artifact name=\"{name}-{version}.module\"><sha256 value=\"{}\"/></artifact>",
            hex::encode(Sha256::digest(module_source(module).as_bytes()))
        )
        .unwrap();
        for variant in module["variants"].as_array().unwrap() {
            if let Some(artifacts) = variant["files"].as_array() {
                for artifact in artifacts {
                    write!(
                        verification,
                        "<artifact name=\"{}\"><sha256 value=\"{}\"/></artifact>",
                        artifact["name"].as_str().unwrap_or(""),
                        "ab".repeat(32)
                    )
                    .unwrap();
                }
            }
        }
        verification.push_str("</component>");
    }
    verification.push_str("</components></verification-metadata>");
    files.push(("gradle/verification-metadata.xml".to_owned(), verification));
    for (path, source) in inputs {
        files.push(((*path).to_owned(), (*source).to_owned()));
    }
    let mut attrs = json!({
        "requirements": requirements,
        "module_metadata": paths,
        "lock_mode": "update",
        "artifacts": {},
        "configuration_attributes": {"runtime": {"org.gradle.usage": "java-runtime"}}
    });
    attrs
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    resolve(
        &files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect::<Vec<_>>(),
        &attrs,
    )
}

pub(super) fn coordinates(result: &Value) -> Vec<String> {
    result["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|target| target["kind"] == "maven_artifact")
        .map(|target| {
            format!(
                "{}:{}:{}",
                target["attrs"]["group"].as_str().unwrap(),
                target["attrs"]["module"].as_str().unwrap(),
                target["attrs"]["version"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn production_selection_converges_a_diamond_and_retracts_evicted_edges() {
    let result = selection(
        &[
            metadata("app", "1", &[("left", "1"), ("shared", "1.9")]),
            metadata("upgrader", "1", &[("left", "2")]),
            metadata("left", "1", &[("obsolete", "7")]),
            metadata("left", "2", &[("shared", "1.10")]),
            metadata("obsolete", "7", &[]),
            metadata("shared", "1.9", &[]),
            metadata("shared", "1.10", &[]),
        ],
        &json!({"runtime": ["g:app:1", "g:upgrader:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        coordinates(&result),
        ["g:app:1", "g:left:2", "g:shared:1.10", "g:upgrader:1"]
    );
    let classpath = result["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["kind"] == "gradle_classpath")
        .unwrap();
    let ids = classpath["deps"].as_array().unwrap();
    let targets = result["targets"].as_array().unwrap();
    let ordered = ids
        .iter()
        .map(|id| {
            let name = id.as_str().unwrap().trim_start_matches("./");
            targets
                .iter()
                .find(|target| target["name"] == name)
                .unwrap()["attrs"]["module"]
                .as_str()
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["app", "upgrader", "left", "shared"]);
    for target in targets
        .iter()
        .filter(|target| target["kind"] == "maven_artifact")
    {
        let inventory = &target["attrs"]["_dependency_inventory"];
        assert_eq!(inventory["namespace"], "maven");
        assert_eq!(
            inventory["name"],
            format!("g:{}", target["attrs"]["module"].as_str().unwrap())
        );
        assert_eq!(inventory["version"], target["attrs"]["version"]);
        assert_eq!(inventory["source_id"].as_str().unwrap().len(), 64);
        assert!(inventory.get("osv_ecosystem").is_none());
    }
}

#[test]
fn gradle_inventory_maps_only_verified_maven_central_artifacts() {
    let mut records = Vec::new();
    for repository in [
        "https://repo.maven.apache.org/maven2",
        "https://private.example/maven",
    ] {
        let result = selection(
            &[metadata("library", "1.2.3", &[])],
            &json!({"runtime": ["g:library:1.2.3"]}),
            &json!({"repositories": [repository]}),
        )
        .unwrap();
        let target = result["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["kind"] == "maven_artifact")
            .unwrap();
        let inventory = &target["attrs"]["_dependency_inventory"];
        assert_eq!(inventory["name"], "g:library");
        assert_eq!(inventory["version"], "1.2.3");
        records.push(inventory.clone());
    }
    assert_eq!(records[0]["osv_ecosystem"], "Maven");
    assert!(records[1].get("osv_ecosystem").is_none());
    assert_ne!(records[0]["source_id"], records[1]["source_id"]);
}

#[test]
fn constraints_do_not_introduce_modules_and_strict_conflicts_do_not_emit_targets() {
    let constrained = selection(
        &[
            metadata("app", "1", &[("shared", "1")]),
            metadata("shared", "1", &[]),
            metadata("shared", "2", &[]),
        ],
        &json!({"runtime": [
            {"group": "g", "module": "absent", "version": {"strictly": "99"}, "constraint": true},
            "g:app:1",
            {"group": "g", "module": "shared", "version": {"requires": "2", "prefers": "3", "rejects": ["1"]}, "constraint": true}
        ]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&constrained), ["g:app:1", "g:shared:2"]);
    let preferred = selection(
        &[metadata("shared", "2", &[])],
        &json!({"runtime": [
            {"group": "g", "module": "shared", "constraint": false},
            {"group": "g", "module": "shared", "version": {"prefers": "2"}, "constraint": true}
        ]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&preferred), ["g:shared:2"]);
    let error = selection(
        &[metadata("shared", "2", &[])],
        &json!({"runtime": ["g:shared:2", {"group": "g", "module": "shared", "version": {"strictly": "1"}, "constraint": true}]}),
        &json!({}),
    )
    .unwrap_err();
    assert!(error.contains("gradle_version_conflict"), "{error}");
    for (constraint, code) in [
        (
            json!({"group": "g", "module": "shared", "constraint": "true"}),
            "gradle_requirement_invalid",
        ),
        (
            json!({"group": "g", "module": "shared", "constraint": true, "attributes": {"org.gradle.usage": "java-api"}}),
            "gradle_dependency_rule_unsupported",
        ),
    ] {
        let error = selection(&[], &json!({"runtime": [constraint]}), &json!({})).unwrap_err();
        assert!(error.contains(code), "{error}");
    }
    let mut platform = metadata("platform", "1", &[]);
    platform["variants"][0]["files"] = json!([]);
    platform["variants"][0]["dependencyConstraints"] = json!([
        {"group": "g", "module": "shared", "version": {"requires": "2"}},
        {"group": "g", "module": "absent", "version": {"requires": "9"}}
    ]);
    let modules = [
        platform.clone(),
        metadata("shared", "1", &[]),
        metadata("shared", "2", &[]),
    ];
    let result = selection(
        &modules,
        &json!({"runtime": ["g:platform:1", "g:shared:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:platform:1", "g:shared:2"]);
    platform["variants"][0]["dependencyConstraints"][0]["version"] = json!({"strictly": "1"});
    let error = selection(
        &[platform, metadata("shared", "2", &[])],
        &json!({"runtime": ["g:platform:1", "g:shared:2"]}),
        &json!({}),
    )
    .unwrap_err();
    assert!(error.contains("gradle_version_conflict"), "{error}");
}

#[test]
fn selected_variants_control_artifacts_and_transitive_closure() {
    let mut library = metadata("lib", "1", &[("runtimeOnly", "1")]);
    let mut api = library["variants"][0].clone();
    api["name"] = json!("apiElements");
    api["attributes"]["org.gradle.usage"] = json!("java-api");
    api["dependencies"] = json!([]);
    api["files"] = json!([{"name": "api.jar", "url": "lib-1-api.jar"}]);
    library["variants"].as_array_mut().unwrap().push(api);
    let result = selection(
        &[library, metadata("runtimeOnly", "1", &[])],
        &json!({"compile": ["g:lib:1"]}),
        &json!({
            "configuration_attributes": {"compile": {"org.gradle.usage": "java-api"}}
        }),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:lib:1"]);
    let library = &result["targets"][0];
    assert_eq!(library["attrs"]["file"], "api.jar");
    assert!(library["attrs"]["urls"][0]
        .as_str()
        .unwrap()
        .ends_with("/g/lib/1/lib-1-api.jar"));
}

#[test]
fn native_catalog_libraries_bundles_and_rich_versions_feed_configuration_selection() {
    let catalog = r#"
[versions]
selected = { strictly = "2", prefer = "1" }
[libraries]
first-lib = { module = "g:first", version.ref = "selected" }
second = "g:second:3"
unused = "g:unused:99"
[bundles]
pair = ["first-lib", "second"]
"#;
    let modules = [
        metadata("first", "1", &[]),
        metadata("first", "2", &[]),
        metadata("second", "3", &[]),
    ];
    let result = selection_with_inputs(&modules, &json!({
        "runtime": [{"bundle": "pair"}, {"group": "g", "module": "first", "version": {"requires": "1"}}]
    }), &json!({}), &[("gradle/libs.versions.toml", catalog)]).unwrap();
    assert_eq!(coordinates(&result), ["g:first:2", "g:second:3"]);
    for target in result["targets"].as_array().unwrap() {
        assert!(target["attrs"]["_affected_srcs"]
            .as_array()
            .unwrap()
            .contains(&json!("gradle/libs.versions.toml")));
    }
    let error = selection_with_inputs(
        &modules,
        &json!({"runtime": [{"library": "missing"}]}),
        &json!({}),
        &[("gradle/libs.versions.toml", catalog)],
    )
    .unwrap_err();
    assert!(error.contains("gradle_catalog_library_missing"), "{error}");
    let error = selection_with_inputs(
        &modules,
        &json!({"runtime": [{"library": "first-lib", "group": "ignored"}]}),
        &json!({}),
        &[("gradle/libs.versions.toml", catalog)],
    )
    .unwrap_err();
    assert!(error.contains("gradle_requirement_invalid"), "{error}");
}

#[test]
fn locked_selection_enforces_pins_and_exact_closure_while_update_reselects() {
    let modules = [metadata("shared", "1", &[]), metadata("shared", "2", &[])];
    let result = selection_with_inputs(
        &modules,
        &json!({"runtime": ["g:shared:1"]}),
        &json!({"lock_mode": "locked"}),
        &[("gradle.lockfile", "g:shared:2=runtime\nempty=\n")],
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:shared:2"]);
    let error = selection_with_inputs(
        &modules,
        &json!({"runtime": ["g:shared:2"]}),
        &json!({"lock_mode": "locked"}),
        &[("gradle.lockfile", "g:shared:1=runtime\nempty=\n")],
    )
    .unwrap_err();
    assert!(error.contains("gradle_version_conflict"), "{error}");
    let error = selection_with_inputs(
        &modules,
        &json!({"runtime": ["g:shared:1"]}),
        &json!({"lock_mode": "locked"}),
        &[(
            "gradle.lockfile",
            "g:shared:1=runtime\ng:obsolete:7=runtime\nempty=\n",
        )],
    )
    .unwrap_err();
    assert!(error.contains("gradle_lockfile_stale"), "{error}");
    let result = selection_with_inputs(
        &modules,
        &json!({"runtime": ["g:shared:2"]}),
        &json!({}),
        &[("gradle.lockfile", "g:shared:1=runtime\nempty=\n")],
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:shared:2"]);
}

#[test]
fn metadata_trust_conflicts_and_unimplemented_native_rules_fail_closed() {
    for (field, value, code) in [
        (
            "available-at",
            json!({"group": "g", "module": "redirect", "version": "2", "url": "../redirect.module"}),
            "gradle_variant_unsupported",
        ),
        (
            "capabilities",
            json!([{"group": "g", "name": "alternative", "version": "1"}]),
            "gradle_capability_unsupported",
        ),
        (
            "files",
            json!([{"name": "shared-1.jar", "url": "shared-1.jar", "sha256": "cd".repeat(32)}]),
            "gradle_metadata_integrity_conflict",
        ),
        (
            "files",
            json!([{"name": "shared-1.jar", "url": "../shared-1.jar"}]),
            "gradle_artifact_url_unsupported",
        ),
    ] {
        let mut module = metadata("shared", "1", &[]);
        module["variants"][0][field] = value;
        let error =
            selection(&[module], &json!({"runtime": ["g:shared:1"]}), &json!({})).unwrap_err();
        assert!(error.contains(code), "{error}");
    }
    let error = selection(
        &[metadata("shared", "1", &[])],
        &json!({"runtime": ["g:shared:1"]}),
        &json!({"libraries": ["unused"]}),
    )
    .unwrap_err();
    assert!(
        error.contains("gradle_selection_override_unsupported"),
        "{error}"
    );
}

#[test]
fn native_base_versions_and_component_status_choose_conflict_winners() {
    for (versions, statuses, expected) in [
        (["1.0.0", "1.0-1"], ["release", "release"], "g:lib:1.0.0"),
        (["1.0", "1.0-1"], ["", ""], "g:lib:1.0"),
        (["-1", "abc"], ["", ""], "g:lib:abc"),
        (
            ["1.0-beta-1", "1.0-beta-2"],
            ["release", "integration"],
            "g:lib:1.0-beta-1",
        ),
    ] {
        let modules = versions
            .iter()
            .zip(statuses)
            .map(|(version, status)| {
                let mut module = metadata("lib", version, &[]);
                if !status.is_empty() {
                    module["component"]["attributes"] = json!({"org.gradle.status": status});
                }
                module
            })
            .collect::<Vec<_>>();
        let result = selection(
            &modules,
            &json!({"runtime": versions.map(|v| format!("g:lib:{v}"))}),
            &json!({}),
        )
        .unwrap();
        assert_eq!(coordinates(&result), [expected]);
    }
    assert_eq!(
        eval("_gradle_version_compare(\"1.rc1\", \"1.RC2\")").unwrap()["output"],
        0
    );
}

#[test]
fn native_rich_selectors_distinguish_preference_conflicts_and_strict_constraints() {
    let mut app = metadata("app", "1", &[]);
    app["variants"][0]["dependencies"] = json!([{"group": "g", "module": "lib", "version": {}}]);
    app["variants"][0]["dependencyConstraints"] = json!([
        {"group": "g", "module": "lib", "version": {"prefers": "1.0.0"}},
        {"group": "g", "module": "lib", "version": {"prefers": "1.0-1"}}
    ]);
    let result = selection(
        &[
            app,
            metadata("lib", "1.0.0", &[]),
            metadata("lib", "1.0-1", &[]),
        ],
        &json!({"runtime": ["g:app:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:app:1", "g:lib:1.0-1"]);

    let mut rules = metadata("rules", "1", &[]);
    rules["variants"][0]["dependencyConstraints"] = json!([
        {"group": "g", "module": "lib", "version": {"strictly": "1.0.0"}}
    ]);
    let result = selection(
        &[
            rules.clone(),
            metadata("lib", "1.0.0", &[]),
            metadata("lib", "1.0-1", &[]),
        ],
        &json!({"runtime": ["g:lib:1.0-1", "g:rules:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:lib:1.0.0", "g:rules:1"]);

    rules["variants"][0]["dependencyConstraints"] = json!([
        {"group": "g", "module": "lib", "version": {"rejects": ["2"]}}
    ]);
    let error = selection(
        &[
            rules.clone(),
            metadata("lib", "1", &[]),
            metadata("lib", "2", &[]),
        ],
        &json!({"runtime": ["g:lib:1", "g:lib:2", "g:rules:1"]}),
        &json!({}),
    )
    .unwrap_err();
    assert!(error.contains("gradle_version_conflict"), "{error}");
    rules["variants"][0]["dependencyConstraints"][0]["version"] = json!({"rejects": ["1"]});
    let result = selection(
        &[
            rules.clone(),
            metadata("lib", "1", &[]),
            metadata("lib", "2", &[]),
        ],
        &json!({"runtime": ["g:lib:1", "g:lib:2", "g:rules:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:lib:2", "g:rules:1"]);

    rules["variants"][0]["dependencies"] = json!([
        {"group": "g", "module": "lib", "version": {"requires": "2", "strictly": "1"}}
    ]);
    rules["variants"][0]["dependencyConstraints"] = json!([]);
    let result = selection(
        &[rules, metadata("lib", "1", &[])],
        &json!({"runtime": ["g:rules:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:lib:1", "g:rules:1"]);
}

#[test]
fn affected_inputs_include_evicted_metadata_that_changes_the_winner() {
    let result = selection(
        &[
            metadata("a", "1", &[("b", "2")]),
            metadata("a", "2", &[("b", "2")]),
            metadata("b", "1", &[("a", "2")]),
            metadata("b", "2", &[("a", "2")]),
        ],
        &json!({"runtime": ["g:a:1", "g:b:1"]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(coordinates(&result), ["g:a:2", "g:b:2"]);
    for target in result["targets"].as_array().unwrap() {
        let paths = target["attrs"]["_affected_srcs"].as_array().unwrap();
        assert!(paths.contains(&json!("metadata/a-1.module")), "{target}");
        assert!(paths.contains(&json!("metadata/b-1.module")), "{target}");
    }
}

#[test]
fn invalid_native_file_entries_are_not_metadata_only() {
    for files in [
        json!([{"url": "lib-1.jar"}]),
        json!([{"name": "lib-1.jar"}]),
    ] {
        let mut module = metadata("lib", "1", &[]);
        module["variants"][0]["files"] = files;
        let error = selection(&[module], &json!({"runtime": ["g:lib:1"]}), &json!({})).unwrap_err();
        assert!(error.contains("gradle_metadata_invalid"), "{error}");
    }
}

#[test]
fn native_metadata_verification_checks_consumed_bytes_and_defaults_on() {
    let source = module_source(&metadata("lib", "1", &[]));
    for configuration in [
        "",
        "<configuration><verify-metadata>true</verify-metadata></configuration>",
        "<configuration><verify-metadata>false</verify-metadata></configuration>",
    ] {
        let verification = format!("<verification-metadata>{configuration}<components><component group=\"g\" name=\"lib\" version=\"1\"><artifact name=\"lib-1.module\"><sha256 value=\"{}\"/></artifact><artifact name=\"lib-1.jar\"><sha256 value=\"{}\"/></artifact></component></components></verification-metadata>", "00".repeat(32), "ab".repeat(32));
        let result = resolve(
            &[
                ("metadata/lib.module", &source),
                ("gradle/verification-metadata.xml", &verification),
            ],
            &json!({
                "requirements": {"runtime": ["g:lib:1"]}, "module_metadata": {"g:lib:1": "metadata/lib.module"},
                "configuration_attributes": {"runtime": {"org.gradle.usage": "java-runtime"}},
                "lock_mode": "update", "artifacts": {}
            }),
        );
        if configuration.contains("false") {
            assert_eq!(coordinates(&result.unwrap()), ["g:lib:1"]);
        } else {
            let error = result.unwrap_err();
            assert!(error.contains("gradle_metadata_unverified"), "{error}");
        }
    }
}

#[test]
fn oscillating_selection_reports_an_unsupported_shape_without_exhausting_rounds() {
    let error = selection(
        &[metadata("a", "1", &[("a", "2")]), metadata("a", "2", &[])],
        &json!({"runtime": ["g:a:1"]}),
        &json!({}),
    )
    .unwrap_err();
    assert!(
        error.contains("gradle_resolution_cycle_unsupported"),
        "{error}"
    );
}

#[test]
#[ignore = "requires Gradle; set STRUO_TEST_GRADLE to its executable"]
fn native_gradle_matches_selected_diamond_lock_and_classpath_order() {
    let modules = native_diamond_modules();
    let selected = selection(
        &modules,
        &json!({"runtime": ["g:app:1", "g:upgrader:1", "g:base:1.0.0", "g:base:1.0-1", "g:status:1.0-beta-1", "g:status:1.0-beta-2"]}),
        &json!({}),
    )
    .unwrap();
    let lock = eval(&format!(
        "gradle_lockfile_encode(None, json_decode({}))",
        Value::from(json!({"runtime": coordinates(&selected)}).to_string())
    ))
    .unwrap()["output"]
        .as_str()
        .unwrap()
        .to_owned();
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    write_native_diamond_repository(root, &modules);
    std::fs::write(
        root.join("settings.gradle"),
        "rootProject.name = 'selection'\n",
    )
    .unwrap();
    let gradle = std::env::var("STRUO_TEST_GRADLE").unwrap_or_else(|_| "gradle".to_owned());
    check_native_diamond_lock_and_classpath(root, &gradle, &lock);
    check_native_diamond_constraints(root, &gradle, &modules);
}

fn native_diamond_modules() -> [Value; 11] {
    let mut release = metadata("status", "1.0-beta-1", &[]);
    release["component"]["attributes"] = json!({"org.gradle.status": "release"});
    let mut integration = metadata("status", "1.0-beta-2", &[]);
    integration["component"]["attributes"] = json!({"org.gradle.status": "integration"});
    [
        metadata("app", "1", &[("left", "1"), ("shared", "1.9")]),
        metadata("upgrader", "1", &[("left", "2")]),
        metadata("left", "1", &[("obsolete", "7")]),
        metadata("left", "2", &[("shared", "1.10")]),
        metadata("obsolete", "7", &[]),
        metadata("shared", "1.9", &[]),
        metadata("shared", "1.10", &[]),
        metadata("base", "1.0.0", &[]),
        metadata("base", "1.0-1", &[]),
        release,
        integration,
    ]
}

fn write_native_diamond_repository(root: &std::path::Path, modules: &[Value]) {
    for module in modules {
        let name = module["component"]["module"].as_str().unwrap();
        let version = module["component"]["version"].as_str().unwrap();
        let directory = root.join(format!("repo/g/{name}/{version}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join(format!("{name}-{version}.module")),
            module_source(module),
        )
        .unwrap();
        std::fs::write(directory.join(format!("{name}-{version}.jar")), []).unwrap();
    }
}

fn check_native_diamond_lock_and_classpath(root: &std::path::Path, gradle: &str, lock: &str) {
    std::fs::write(root.join("gradle.lockfile"), lock).unwrap();
    std::fs::write(root.join("build.gradle"), r"
repositories { maven { url = uri('repo'); metadataSources { gradleMetadata() } } }
configurations {
    runtime { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) } }
}
dependencyLocking { lockAllConfigurations(); lockMode = LockMode.STRICT }
dependencies {
    runtime 'g:app:1'; runtime 'g:upgrader:1'
    runtime 'g:base:1.0.0'; runtime 'g:base:1.0-1'
    runtime 'g:status:1.0-beta-1'; runtime 'g:status:1.0-beta-2'
}
tasks.register('verify') {
    doLast {
        assert configurations.runtime.files*.name == ['app-1.jar', 'upgrader-1.jar', 'base-1.0.0.jar', 'status-1.0-beta-1.jar', 'left-2.jar', 'shared-1.10.jar']
    }
}
").unwrap();
    for write_locks in [false, true] {
        let mut command = std::process::Command::new(gradle);
        command
            .current_dir(root)
            .env("GRADLE_USER_HOME", root.join("gradle-home"))
            .args(["--offline", "--no-daemon", "--console=plain", "verify"]);
        if write_locks {
            command.arg("--write-locks");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.join("gradle.lockfile")).unwrap(),
            lock
        );
    }
}

fn check_native_diamond_constraints(root: &std::path::Path, gradle: &str, modules: &[Value]) {
    let selected = selection(
        modules,
        &json!({"runtime": ["g:app:1",
            {"group": "g", "module": "left", "version": {"requires": "2", "prefers": "3", "rejects": ["1"]}, "constraint": true},
            {"group": "g", "module": "unused", "version": {"strictly": "99"}, "constraint": true}
        ]}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(
        coordinates(&selected),
        ["g:app:1", "g:left:2", "g:shared:1.10"]
    );
    std::fs::remove_file(root.join("gradle.lockfile")).unwrap();
    std::fs::write(root.join("build.gradle"), r"
repositories { maven { url = uri('repo'); metadataSources { gradleMetadata() } } }
configurations {
    runtime { attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) } }
}
dependencies {
    runtime 'g:app:1'
    constraints {
        runtime('g:left:2') { version { prefer '3'; reject '1' } }
        runtime('g:unused:99') { version { strictly '99' } }
    }
}
tasks.register('verify') {
    doLast { assert configurations.runtime.files*.name == ['app-1.jar', 'left-2.jar', 'shared-1.10.jar'] }
}
").unwrap();
    let output = std::process::Command::new(gradle)
        .current_dir(root)
        .env("GRADLE_USER_HOME", root.join("gradle-home"))
        .args(["--offline", "--no-daemon", "--console=plain", "verify"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
