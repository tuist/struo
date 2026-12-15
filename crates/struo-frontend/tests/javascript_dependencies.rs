use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use struo_frontend::analysis::AnalysisOptions;
use struo_frontend::{AttrValue, GraphTarget};
use tempfile::TempDir;

const MANAGERS: [&str; 5] = ["pnpm", "npm", "bun", "yarn1", "berry"];

#[test]
fn frozen_yarn_layout_policies_are_not_silently_ignored() {
    for (manager, path, contents) in [
        (
            "yarn1",
            "package.json",
            r#"{"private":true,"workspaces":{"packages":["packages/*"],"nohoist":["**/is-number"]}}"#,
        ),
        (
            "yarn1",
            "packages/a/package.json",
            r#"{"name":"a","workspaces":{"nohoist":["is-number"]}}"#,
        ),
        (
            "berry",
            ".yarnrc.yml",
            "nodeLinker: node-modules\nnmHoistingLimits: workspaces\n",
        ),
        (
            "berry",
            ".yarnrc.yml",
            "nodeLinker: pnpm\nnmSelfReferences: false\n",
        ),
        (
            "berry",
            "packages/a/package.json",
            r#"{"name":"a","installConfig":{"hoistingLimits":"dependencies"}}"#,
        ),
    ] {
        let workspace = workspace(manager);
        fs::write(workspace.path().join(path), contents).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        assert!(
            graph
                .iter()
                .flat_map(|target| &target.diagnostics)
                .any(|diagnostic| diagnostic.code == "javascript.yarn_layout"),
            "{manager} {path}: {graph:?}"
        );
        assert!(!graph
            .iter()
            .any(|target| target.kind == "javascript_package"));
    }
}

#[test]
fn berry_unknown_conditions_are_not_unconditional_packages() {
    for condition in [
        "kernel=linux",
        "os=",
        "os==linux",
        "os=linux&",
        "os=linux&os=darwin",
    ] {
        let workspace = workspace("berry");
        let path = workspace.path().join("yarn.lock");
        let text = fs::read_to_string(&path).unwrap().replacen(
            "  version: 7.0.5\n",
            &format!("  version: 7.0.5\n  conditions: '{condition}'\n"),
            1,
        );
        fs::write(path, text).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        assert!(
            graph
                .iter()
                .flat_map(|target| &target.diagnostics)
                .any(|diagnostic| diagnostic.code == "javascript.yarn_conditions"),
            "{condition}: {graph:?}"
        );
    }
}

#[test]
fn frozen_yarn_default_layout_settings_remain_supported() {
    for manager in ["yarn1", "berry"] {
        let workspace = workspace(manager);
        let path = workspace.path().join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        if manager == "yarn1" {
            manifest["workspaces"] = serde_json::json!({"packages":["packages/*"], "nohoist":[]});
        } else {
            manifest["installConfig"] =
                serde_json::json!({"hoistingLimits":"none", "selfReferences":true});
            fs::write(
                workspace.path().join(".yarnrc.yml"),
                "nodeLinker: node-modules\nnmHoistingLimits: none\nnmSelfReferences: true\n",
            )
            .unwrap();
            let lock = workspace.path().join("yarn.lock");
            let os = match std::env::consts::OS {
                "macos" => "darwin",
                "windows" => "win32",
                other => other,
            };
            let arch = match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            };
            let text = fs::read_to_string(&lock).unwrap().replacen(
                "  version: 7.0.5\n",
                &format!("  version: 7.0.5\n  conditions: 'os={os}&cpu={arch}'\n"),
                1,
            );
            fs::write(lock, text).unwrap();
        }
        fs::write(path, manifest.to_string()).unwrap();
        assert_eq!(
            load(&workspace)
                .iter()
                .filter(|target| target.kind == "javascript_package")
                .count(),
            13
        );
    }
}

#[test]
fn stock_react_native_application_lifecycle_contexts_fit_the_budget() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("prelude/examples/react-native-application-minimal");
    let workspace = TempDir::new().unwrap();
    for entry in walkdir::WalkDir::new(&source) {
        let entry = entry.unwrap();
        let destination = workspace
            .path()
            .join(entry.path().strip_prefix(&source).unwrap());
        if entry.file_type().is_dir() {
            fs::create_dir_all(destination).unwrap();
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
    let targets = struo_frontend::load_toml_str(
        "struo.toml",
        &fs::read_to_string(workspace.path().join("struo.toml")).unwrap(),
    )
    .unwrap();
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(workspace.path()).unwrap();
    let graph = engine
        .load_graph_workspace_from_targets(workspace.path(), targets)
        .unwrap();
    for target in &graph {
        assert!(
            target.diagnostics.is_empty(),
            "{}: {:?}",
            target.label.id,
            target.diagnostics
        );
    }
    assert!(graph
        .iter()
        .any(|target| target.label.id == "AndroidBundle"));
    let builds: Vec<_> = graph
        .iter()
        .filter(|target| target.kind == "javascript_package_build")
        .collect();
    assert!(builds.len() > 500, "keep no-hook package materialization");
    let entries: usize = builds
        .iter()
        .map(|target| match target.attrs.get("_plan") {
            Some(AttrValue::List(plan)) => plan.len(),
            _ => panic!("missing lifecycle plan"),
        })
        .sum();
    assert!(entries <= 100_000, "{entries} lifecycle context entries");
}

#[test]
fn lifecycle_kind_is_discoverable_and_selectively_executable() {
    let schemas = struo_frontend::built_in_target_kind_schemas_result().unwrap();
    let schema = schemas
        .iter()
        .find(|schema| schema.kind == "javascript_package_build")
        .expect("lifecycle kind must be publicly discoverable");
    assert!(!schema.examples.is_empty());
    for example in &schema.examples {
        struo_frontend::load_target_kind_example(schema, &example.slug).unwrap();
    }
    let workspace = TempDir::new().unwrap();
    let engine = struo_frontend::analysis::AnalysisEngine::for_target_kinds(
        workspace.path(),
        AnalysisOptions::default(),
        &BTreeSet::from([schema.kind.clone()]),
    )
    .unwrap();
    assert!(engine.target_kind_has_impl(&schema.kind));
}

#[test]
fn lifecycle_context_expansion_has_a_bounded_failure() {
    let workspace = TempDir::new().unwrap();
    fs::write(
        workspace.path().join("struo.toml"),
        "[[target]]\nname = 'deps'\nkind = 'javascript_dependencies'\n",
    )
    .unwrap();
    let manifest = serde_json::json!({"name":"app","dependencies":{"chain0":"1.0.0"}});
    fs::write(workspace.path().join("package.json"), manifest.to_string()).unwrap();
    let mut packages = serde_json::Map::new();
    packages.insert(String::new(), manifest);
    for index in 0..400 {
        let mut entry = serde_json::json!({"version":"1.0.0","resolved":format!("https://registry.example/chain{index}.tgz"),"integrity":"sha512-dGVzdA==","hasInstallScript":true});
        if index < 399 {
            entry["dependencies"] = serde_json::json!({format!("chain{}",index + 1):"1.0.0"});
        }
        packages.insert(format!("node_modules/chain{index}"), entry);
    }
    fs::write(
        workspace.path().join("package-lock.json"),
        serde_json::json!({"lockfileVersion":3,"packages":packages}).to_string(),
    )
    .unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let owner = graph
        .iter()
        .find(|target| target.label.id == "deps")
        .unwrap();
    assert!(
        owner
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "javascript.lifecycle_context_limit"),
        "{:?}",
        owner.diagnostics
    );
}

#[test]
fn lifecycle_contexts_keep_hook_dependencies_and_components() {
    for disabled in [false, true] {
        let workspace = TempDir::new().unwrap();
        fs::write(
            workspace.path().join("struo.toml"),
            "[[target]]\nname = 'deps'\nkind = 'javascript_dependencies'\n",
        )
        .unwrap();
        let manifest = serde_json::json!({"name":"app","dependencies":{"a":"1.0.0"}});
        fs::write(workspace.path().join("package.json"), manifest.to_string()).unwrap();
        if disabled {
            fs::write(workspace.path().join(".npmrc"), "ignore-scripts=true\n").unwrap();
        }
        let mut packages = serde_json::Map::new();
        packages.insert(String::new(), manifest);
        for (name, dependencies, hooks) in [
            ("a", serde_json::json!({"b":"1.0.0"}), true),
            ("b", serde_json::json!({"a":"1.0.0","c":"1.0.0"}), false),
            ("c", serde_json::json!({"d":"1.0.0"}), true),
            ("d", serde_json::json!({}), false),
        ] {
            packages.insert(
                format!("node_modules/{name}"),
                serde_json::json!({"version":"1.0.0","resolved":format!("https://registry.example/{name}.tgz"),"integrity":"sha512-dGVzdA==","dependencies":dependencies,"hasInstallScript":hooks}),
            );
        }
        fs::write(
            workspace.path().join("package-lock.json"),
            serde_json::json!({"lockfileVersion":3,"packages":packages}).to_string(),
        )
        .unwrap();
        let graph = load(&workspace);
        let builds: Vec<_> = graph
            .iter()
            .filter(|target| target.kind == "javascript_package_build")
            .collect();
        assert_eq!(builds.len(), 3, "a and b must remain one component");
        for target in &builds {
            let own: serde_json::Value = serde_json::from_str(string_attr(target, "_own")).unwrap();
            let own = own.as_object().unwrap();
            let Some(AttrValue::List(plan)) = target.attrs.get("_plan") else {
                panic!("missing lifecycle plan");
            };
            let copies: Vec<_> = plan
                .iter()
                .filter_map(AttrValue::as_str)
                .filter(|line| line.starts_with("C\t"))
                .collect();
            let expected = if disabled || own.contains_key("node_modules/d") {
                own.len()
            } else if own.contains_key("node_modules/a") {
                4
            } else {
                2
            };
            assert_eq!(copies.len(), expected, "{own:?}: {plan:?}");
            for line in copies {
                let fields: Vec<_> = line.split('\t').collect();
                if fields.len() == 5 {
                    assert!(!own.contains_key(fields[4]));
                    assert!(target.dependency_edges["builds"].contains(&fields[3].to_owned()));
                }
            }
            assert!(own.values().all(|entry| entry["allowed"] == !disabled));
        }
    }
}

fn workspace(manager: &str) -> TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/javascript_lockfiles")
        .join(manager);
    let workspace = TempDir::new().unwrap();
    for entry in walkdir::WalkDir::new(&source) {
        let entry = entry.unwrap();
        let destination = workspace
            .path()
            .join(entry.path().strip_prefix(&source).unwrap());
        if entry.file_type().is_dir() {
            fs::create_dir_all(destination).unwrap();
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
    fs::write(
        workspace.path().join("struo.toml"),
        "[[target]]\nname = \"deps\"\nkind = \"javascript_dependencies\"\n",
    )
    .unwrap();
    workspace
}

fn load(workspace: &TempDir) -> Vec<GraphTarget> {
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    for target in &graph {
        assert!(
            target.diagnostics.is_empty(),
            "{}: {:?}",
            target.label.id,
            target.diagnostics
        );
    }
    graph
}

fn string_attr<'a>(target: &'a GraphTarget, name: &str) -> &'a str {
    match target.attrs.get(name) {
        Some(AttrValue::String(value)) => value,
        other => panic!("{}: {name} = {other:?}", target.label.id),
    }
}

fn locked_closure(graph: &[GraphTarget], id: &str) -> BTreeSet<String> {
    let target = graph.iter().find(|target| target.label.id == id).unwrap();
    target
        .deps
        .iter()
        .map(|dep| graph.iter().find(|target| &target.label.id == dep).unwrap())
        .filter(|target| target.kind == "javascript_package")
        .map(|package| {
            format!(
                "{}@{}",
                string_attr(package, "package_name"),
                string_attr(package, "version")
            )
        })
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(ToString::to_string).collect()
}

#[test]
fn react_native_identity_uses_its_selected_hermes_not_an_unrelated_root_version() {
    let workspace = TempDir::new().unwrap();
    let manifest = serde_json::json!({"name":"app","dependencies":{"react-native":"0.86.0","hermes-compiler":"0.13.0"}});
    fs::write(workspace.path().join("package.json"), manifest.to_string()).unwrap();
    let package = |version: &str, dependencies: serde_json::Value| serde_json::json!({"version":version,"resolved":"https://registry.example/package.tgz","integrity":"sha512-dGVzdA==","dependencies":dependencies});
    fs::write(workspace.path().join("package-lock.json"), serde_json::json!({"lockfileVersion":3,"packages":{
        "":manifest,
        "node_modules/react-native":package("0.86.0",serde_json::json!({"hermes-compiler":"0.14.0"})),
        "node_modules/hermes-compiler":package("0.13.0",serde_json::json!({})),
        "node_modules/react-native/node_modules/hermes-compiler":package("0.14.0",serde_json::json!({}))
    }}).to_string()).unwrap();
    fs::write(workspace.path().join("struo.toml"), "[[target]]\nname = 'Dependencies'\nkind = 'react_native_dependencies'\n[target.attrs]\nresolver_inputs = ['package.json', 'package-lock.json']\n").unwrap();
    let graph = load(&workspace);
    let target = graph
        .iter()
        .find(|target| target.label.id == "Dependencies")
        .unwrap();
    assert_eq!(string_attr(target, "_react_native_version"), "0.86.0");
    assert_eq!(string_attr(target, "_hermes_version"), "0.14.0");
    assert_eq!(target.deps, vec!["Dependencies.js.node_modules"]);
}

#[test]
fn later_react_native_loading_cannot_replace_graph_dependency_resolution() {
    let schemas = struo_frontend::built_in_target_kind_schemas_result().unwrap();
    let owners = schemas
        .iter()
        .filter(|schema| schema.kind == "javascript_dependencies")
        .collect::<Vec<_>>();
    assert_eq!(owners.len(), 1);
    for name in ["resolution", "metadata_generation", "berry_yarn"] {
        assert!(owners[0].attrs.iter().any(|attr| attr.name == name));
    }
    assert!(owners[0]
        .attrs
        .iter()
        .any(|attr| attr.name == "install_args" && attr.docs.contains("Unsupported")));
    assert!(schemas.iter().any(|schema| {
        schema.kind == "react_native_dependencies"
            && schema
                .attrs
                .iter()
                .any(|attr| attr.name == "modules_snapshot")
    }));
    let workspace = workspace("pnpm");
    let graph = load(&workspace);
    assert!(graph
        .iter()
        .any(|target| target.kind == "javascript_package"));
    assert!(graph.iter().any(|target| target.label.id == "node_modules"));
    assert!(graph
        .iter()
        .any(|target| target.label.id == "packages+a.node_modules"));
}

#[test]
fn react_native_pnpm_exposes_native_plugin_paths_without_arbitrary_version_selection() {
    for ambiguous in [false, true] {
        let workspace = TempDir::new().unwrap();
        fs::write(
            workspace.path().join("package.json"),
            r#"{"dependencies":{"react-native":"0.82.0"}}"#,
        )
        .unwrap();
        let extra_package = if ambiguous {
            "  '@react-native/gradle-plugin@0.81.0':\n    resolution: {integrity: sha512-dGVzdA==}\n"
        } else {
            ""
        };
        let extra_snapshot = if ambiguous {
            "  '@react-native/gradle-plugin@0.81.0': {}\n"
        } else {
            ""
        };
        let extra_edge = if ambiguous {
            "      old-plugin: '@react-native/gradle-plugin@0.81.0'\n"
        } else {
            ""
        };
        fs::write(workspace.path().join("pnpm-lock.yaml"), format!("lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      react-native: {{specifier: 0.82.0, version: 0.82.0}}\npackages:\n  react-native@0.82.0:\n    resolution: {{integrity: sha512-dGVzdA==}}\n  '@react-native/gradle-plugin@0.82.0':\n    resolution: {{integrity: sha512-dGVzdA==}}\n{extra_package}snapshots:\n  react-native@0.82.0:\n    dependencies:\n      '@react-native/gradle-plugin': 0.82.0\n{extra_edge}  '@react-native/gradle-plugin@0.82.0': {{}}\n{extra_snapshot}")).unwrap();
        fs::write(workspace.path().join("struo.toml"), "[[target]]\nname = 'Dependencies'\nkind = 'react_native_dependencies'\n[target.attrs]\nresolver_inputs = ['package.json', 'pnpm-lock.yaml']\n").unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        if ambiguous {
            assert!(
                graph
                    .iter()
                    .flat_map(|target| &target.diagnostics)
                    .any(|diagnostic| diagnostic.code == "javascript.react_native_hoist"),
                "{graph:?}"
            );
        } else {
            let layout = graph
                .iter()
                .find(|target| target.label.id == "Dependencies.js.node_modules")
                .unwrap();
            let Some(AttrValue::List(plan)) = layout.attrs.get("_plan") else {
                panic!("missing layout plan")
            };
            assert!(plan.iter().any(|line| matches!(line, AttrValue::String(line) if line.starts_with("L\tnode_modules/@react-native/gradle-plugin\t"))), "{plan:?}");
        }
    }
}

#[test]
fn frozen_pnpm_layout_policies_and_hooks_are_not_silently_ignored() {
    for (path, contents) in [
        (".npmrc", "node-linker=hoisted\n"),
        (".npmrc", "\"public-hoist-pattern\"[]=*\n"),
        (".pnpmfile.cjs", "module.exports = {}"),
        (
            "package.json",
            "{\"pnpm\":{\"overrides\":{\"foo\":\"2.0.0\"}}}",
        ),
        ("package.json", "{\"pnpm\":{\"packageExtensions\":{}}}"),
        ("package.json", "{\"pnpm\":{\"patchedDependencies\":{}}}"),
        ("package.json", "{\"pnpm\":{\"supportedArchitectures\":{}}}"),
    ] {
        let workspace = workspace("pnpm");
        fs::write(workspace.path().join(path), contents).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        assert!(
            graph
                .iter()
                .flat_map(|target| &target.diagnostics)
                .any(|diagnostic| diagnostic.code == "javascript.resolution_configuration"),
            "{path}: {graph:?}"
        );
        assert!(!graph
            .iter()
            .any(|target| target.kind == "javascript_package"));
    }
}

#[test]
fn native_installer_attributes_are_rejected_before_graph_selection() {
    for kind in ["javascript_dependencies", "react_native_dependencies"] {
        for attribute in [
            "allow_network = true",
            "install_args = ['--ignore-scripts']",
            "package_manager_files = ['custom.npmrc']",
            "package_manager_executable = 'vendored.cjs'",
            "package_json = 'custom.json'",
            "npmrc = 'custom.npmrc'",
            "node = '/custom/node'",
        ] {
            let workspace = workspace("pnpm");
            fs::write(
                workspace.path().join("struo.toml"),
                format!(
                    "[[target]]\nname = 'deps'\nkind = '{kind}'\n[target.attrs]\n{attribute}\n"
                ),
            )
            .unwrap();
            let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
            let target = graph
                .iter()
                .find(|target| target.label.id == "deps")
                .unwrap();
            let diagnostic = target
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == "javascript.native_install_attribute")
                .unwrap_or_else(|| panic!("{:?}", target.diagnostics));
            assert!(diagnostic
                .repairs
                .iter()
                .any(|repair| repair.contains("Remove")));
            assert!(!graph
                .iter()
                .any(|target| target.kind == "javascript_package"));
        }
    }
}

#[test]
fn deferred_registry_requests_never_serialize_npmrc_credentials() {
    let workspace = workspace("pnpm");
    fs::write(workspace.path().join("struo.toml"), "[[target]]\nname = 'deps'\nkind = 'javascript_dependencies'\n[target.attrs]\nresolution = 'update'\nmetadata_generation = 'audit-refresh'\n").unwrap();
    fs::write(
        workspace.path().join(".npmrc"),
        "//registry.npmjs.org/:_authToken=credential-marker-must-not-leak\n",
    )
    .unwrap();
    let graph = load(&workspace);
    assert!(graph.iter().any(|target| target.deferred.is_some()));
    let serialized = serde_json::to_string(&graph).unwrap();
    assert!(!serialized.contains("credential-marker-must-not-leak"));
    assert!(!serialized.contains("_authToken"));
}

#[test]
fn pnpm_updates_reject_unimplemented_native_selection_policies() {
    for (file, contents, supported) in [
        (".npmrc", "auto-install-peers=false\n", false),
        (".npmrc", "save=true\rauto-install-peers=false\r", false),
        (".npmrc", "\u{feff}auto-install-peers=false\n", false),
        (".npmrc", "prefer-workspace-packages=true\n", false),
        (".npmrc", "prefer-workspace-packages\n", false),
        (".npmrc", "link-workspace-packages=deep\n", false),
        (".npmrc", "pnpmfile=hooks.cjs\n", false),
        (".npmrc", "pnpmfile[]=hooks.cjs\n", false),
        (".npmrc", "\"pnpmfile[]\"=hooks.cjs\n", false),
        (".npmrc", "prefer-workspace-packages ; prefer local\n", false),
        (".npmrc", "auto-install-peers[]=false\nauto-install-peers=true\n", false),
        ("pnpm-workspace.yaml", "autoInstallPeers: false\n", false),
        ("pnpm-workspace.yaml", "preferWorkspacePackages: true\n", false),
        ("pnpm-workspace.yaml", "linkWorkspacePackages: true\n", false),
        (".pnpmfile.cjs", "module.exports = {hooks: {readPackage: p => p}}", false),
        (".pnpmfile.mjs", "export default {hooks: {readPackage: p => p}}", false),
        (".npmrc", "auto-install-peers=true\nprefer-workspace-packages=false\nlink-workspace-packages=false\n", true),
        (".npmrc", "auto-install-peers=\"true\"\n", true),
        (".npmrc", "auto-install-peers=\n", true),
        (".npmrc", "auto-install-peers=\"\"\n", true),
        (".npmrc", "auto-install-peers=true # defaults\n", true),
        (".npmrc", "auto-install-peers=false\nauto-install-peers=true\n", true),
        ("pnpm-workspace.yaml", "autoInstallPeers: true\npreferWorkspacePackages: false\nlinkWorkspacePackages: false\n", true),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join("package.json"), "{}").unwrap();
        fs::write(workspace.path().join("struo.toml"), "[[target]]\nname = 'deps'\nkind = 'javascript_dependencies'\n[target.attrs]\nlockfile = 'pnpm-lock.yaml'\nresolution = 'update'\nmetadata_generation = 'policy-review'\n").unwrap();
        fs::write(workspace.path().join(file), contents).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let owner = graph.iter().find(|target| target.label.id == "deps").unwrap();
        assert_eq!(
            owner.diagnostics.iter().any(|diagnostic| diagnostic.code == "javascript.resolution_configuration"),
            !supported,
            "{file}: {contents}: {:?}", owner.diagnostics
        );
        if supported {
            assert!(owner.diagnostics.is_empty(), "{:?}", owner.diagnostics);
        }
    }
}

#[test]
fn each_lockfile_yields_one_fetch_per_package_and_per_member_closures() {
    let root = set(&["@types/is-number@7.0.5", "is-number@6.0.0", "is-odd@3.0.1"]);
    let b_only = set(&[
        "is-buffer@1.1.6",
        "is-even@1.0.0",
        "is-number@3.0.0",
        "is-odd@0.1.2",
        "kind-of@3.2.2",
    ]);
    let a_only = set(&[
        "is-number@7.0.0",
        "js-tokens@4.0.0",
        "loose-envify@1.4.0",
        "react@18.3.1",
        "use-sync-external-store@1.7.0",
    ]);
    for manager in MANAGERS {
        let workspace = workspace(manager);
        let graph = load(&workspace);
        let packages = graph
            .iter()
            .filter(|target| target.kind == "javascript_package")
            .collect::<Vec<_>>();
        assert_eq!(
            packages.len(),
            13,
            "{manager}: one fetch per locked package"
        );

        assert_eq!(locked_closure(&graph, "node_modules"), root, "{manager}");
        assert_eq!(
            locked_closure(&graph, "packages+b.node_modules"),
            &root | &b_only,
            "{manager}: b waits only on its own closure and the root's"
        );
        assert_eq!(
            locked_closure(&graph, "packages+a.node_modules"),
            &(&root | &b_only) | &a_only,
            "{manager}: a links workspace member b, so it needs b's closure too"
        );

        let owner = graph
            .iter()
            .find(|target| target.label.id == "deps")
            .unwrap();
        assert_eq!(
            owner.deps.iter().cloned().collect::<BTreeSet<_>>(),
            set(&[
                "node_modules",
                "packages+a.node_modules",
                "packages+b.node_modules"
            ]),
            "{manager}"
        );
    }
}

#[test]
fn fetch_targets_carry_the_lockfile_pin_and_source() {
    let is_number_6 = "sha512-Wu1VHeILBK8KAWJUAiSZQX94GmOE45Rg6/538fKwiloUu21KncEkYGPqob2oSZ5mUT73vLGrHQjKw3KMPwfDzg==";
    for (manager, url, integrity) in [
        (
            "pnpm",
            "https://registry.npmjs.org/is-number/-/is-number-6.0.0.tgz",
            is_number_6,
        ),
        (
            "npm",
            "https://registry.npmjs.org/is-number/-/is-number-6.0.0.tgz",
            is_number_6,
        ),
        (
            "bun",
            "https://registry.npmjs.org/is-number/-/is-number-6.0.0.tgz",
            is_number_6,
        ),
        (
            "yarn1",
            "https://registry.yarnpkg.com/is-number/-/is-number-6.0.0.tgz",
            is_number_6,
        ),
        (
            "berry",
            ".yarn/cache/is-number-npm-6.0.0-30881e83e6-5da4c68401.zip",
            "sha512:5da4c68401529675c575878d2760d66f18eaef4b014858577f6003daf66488d7fe4eae684b1e8574e3fa1bb447c6c6c56b8491d2b4b3239da2d32e5f6f218008",
        ),
    ] {
        let workspace = workspace(manager);
        let graph = load(&workspace);
        let package = graph
            .iter()
            .find(|target| target.kind == "javascript_package" && string_attr(target, "package_name") == "is-number" && string_attr(target, "version") == "6.0.0")
            .unwrap_or_else(|| panic!("{manager}: no fetch target for is-number@6.0.0"));
        assert_eq!(string_attr(package, "url"), url, "{manager}");
        assert_eq!(string_attr(package, "integrity"), integrity, "{manager}");
        let AttrValue::Map(inventory) = &package.attrs["_dependency_inventory"] else {
            panic!("{manager}: missing inventory")
        };
        assert_eq!(inventory["name"].as_str(), Some("is-number"));
        assert_eq!(inventory["version"].as_str(), Some("6.0.0"));
        assert_eq!(inventory["source_id"].as_str().unwrap().len(), 64);
        if manager == "berry" {
            assert_eq!(inventory["source_id"].as_str().unwrap(), hex::encode(Sha256::digest(format!("npm.source.v1\npath:{url}").as_bytes())));
        }
        assert_eq!(
            inventory.get("osv_ecosystem").and_then(AttrValue::as_str),
            matches!(manager, "npm" | "pnpm" | "bun").then_some("npm")
        );
        let scoped = graph
            .iter()
            .find(|target| target.kind == "javascript_package" && string_attr(target, "package_name") == "@types/is-number")
            .unwrap_or_else(|| panic!("{manager}: scoped package target"));
        assert_eq!(string_attr(scoped, "package_name"), "@types/is-number");
    }
}

#[test]
fn npm_inventory_preserves_exact_declarations_for_private_and_versioned_packages() {
    let workspace = workspace("npm");
    let path = workspace.path().join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    for entry in lock["packages"].as_object_mut().unwrap().values_mut() {
        if !entry["resolved"]
            .as_str()
            .is_some_and(|url| url.contains("/is-number-"))
        {
            continue;
        }
        match entry["version"].as_str().unwrap() {
            "6.0.0" => {
                entry["license"] = "MIT OR Apache-2.0".into();
                entry["resolved"] = "https://private.example/is-number-6.0.0.tgz".into();
            }
            "3.0.0" => entry["license"] = "MIT AND (Apache-2.0 OR BSD-2-Clause)".into(),
            _ => {
                entry.as_object_mut().unwrap().remove("license");
            }
        }
    }
    fs::write(&path, lock.to_string()).unwrap();
    let graph = load(&workspace);
    for package in graph.iter().filter(|target| {
        target.kind == "javascript_package" && string_attr(target, "package_name") == "is-number"
    }) {
        let AttrValue::Map(inventory) = &package.attrs["_dependency_inventory"] else {
            panic!("missing inventory")
        };
        let expected = match string_attr(package, "version") {
            "6.0.0" => Some("MIT OR Apache-2.0"),
            "3.0.0" => Some("MIT AND (Apache-2.0 OR BSD-2-Clause)"),
            _ => None,
        };
        assert_eq!(
            inventory
                .get("license_declaration")
                .and_then(AttrValue::as_str),
            expected
        );
        if expected.is_some() {
            assert_eq!(
                inventory["license_provenance"].as_str(),
                Some("package-lock.json#packages.license")
            );
        }
        if string_attr(package, "version") == "6.0.0" {
            assert!(!inventory.contains_key("osv_ecosystem"));
        }
    }
    lock["packages"]["node_modules/is-number"]["license"] = "BSD-2-Clause".into();
    fs::write(path, lock.to_string()).unwrap();
    let graph = load(&workspace);
    let package = graph
        .iter()
        .find(|target| {
            target.kind == "javascript_package"
                && string_attr(target, "package_name") == "is-number"
                && string_attr(target, "version") == "6.0.0"
        })
        .unwrap();
    let AttrValue::Map(inventory) = &package.attrs["_dependency_inventory"] else {
        panic!("missing inventory")
    };
    assert!(!inventory.contains_key("license_declaration"));
}

#[test]
fn npm_inventory_does_not_map_mismatched_or_traversing_tarballs() {
    for url in [
        "https://registry.npmjs.org/is-number/-/is-number-5.0.0.tgz",
        "https://registry.npmjs.org/is-number/-/../is-number-5.0.0.tgz",
        "https://registry.npmjs.org/is-number/-/%2e%2e/is-number-5.0.0.tgz",
    ] {
        let workspace = workspace("npm");
        let lockfile = workspace.path().join("package-lock.json");
        let mut lock: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&lockfile).unwrap()).unwrap();
        lock["packages"]["node_modules/is-number"]["resolved"] = url.into();
        fs::write(lockfile, lock.to_string()).unwrap();
        let graph = load(&workspace);
        let package = graph
            .iter()
            .find(|target| {
                target.kind == "javascript_package"
                    && string_attr(target, "package_name") == "is-number"
                    && string_attr(target, "version") == "6.0.0"
                    && string_attr(target, "url") == url
            })
            .unwrap();
        let AttrValue::Map(inventory) = &package.attrs["_dependency_inventory"] else {
            panic!("missing inventory")
        };
        assert!(
            !inventory.contains_key("osv_ecosystem"),
            "{url}: {inventory:?}"
        );
        assert_eq!(
            inventory["source_id"].as_str().unwrap(),
            hex::encode(Sha256::digest(format!("npm.source.v1\n{url}").as_bytes()))
        );
    }
}

#[test]
fn yarn_aliases_share_archives_without_losing_distinct_locked_children() {
    let workspace = workspace("yarn1");
    let path = workspace.path().join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["dependencies"] =
        serde_json::json!({"left":"npm:is-number@6.0.0", "right":"npm:is-number@6.0.0"});
    manifest.as_object_mut().unwrap().remove("devDependencies");
    fs::write(path, manifest.to_string()).unwrap();
    let path = workspace.path().join("yarn.lock");
    let mut lock = fs::read_to_string(&path).unwrap();
    for (alias, range) in [("left", "^0.1.2"), ("right", "^3.0.1")] {
        writeln!(lock, "\n\"{alias}@npm:is-number@6.0.0\":\n  version \"6.0.0\"\n  resolved \"https://registry.yarnpkg.com/is-number/-/is-number-6.0.0.tgz\"\n  integrity sha512-Wu1VHeILBK8KAWJUAiSZQX94GmOE45Rg6/538fKwiloUu21KncEkYGPqob2oSZ5mUT73vLGrHQjKw3KMPwfDzg==\n  dependencies:\n    is-odd \"{range}\"").unwrap();
    }
    fs::write(path, lock).unwrap();
    let graph = load(&workspace);
    let closure = locked_closure(&graph, "node_modules");
    assert!(closure.contains("is-odd@0.1.2"), "{closure:?}");
    assert!(closure.contains("is-odd@3.0.1"), "{closure:?}");
    assert_eq!(
        graph
            .iter()
            .filter(|target| target.kind == "javascript_package"
                && string_attr(target, "package_name") == "is-number"
                && string_attr(target, "version") == "6.0.0")
            .count(),
        1
    );
}

#[test]
fn npm_optional_platform_failures_remove_the_parent_but_not_required_errors() {
    for required in [false, true] {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("struo.toml"),
            "[[target]]\nname = 'dependencies'\nkind = 'javascript_dependencies'\n",
        )
        .unwrap();
        let manifest = serde_json::json!({"optionalDependencies":{"a":"1"},"dependencies":if required {serde_json::json!({"b":"1"})} else {serde_json::json!({})}});
        fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
        let lock = serde_json::json!({"lockfileVersion":3,"packages":{"":manifest,"node_modules/a":{"version":"1.0.0","resolved":"https://example.test/a.tgz","integrity":"sha512-YQ==","dependencies":{"b":"1"}},"node_modules/a/node_modules/b":{"version":"1.0.0","resolved":"https://example.test/b.tgz","integrity":"sha512-Yg==","os":[if std::env::consts::OS == "linux" {"darwin"} else {"linux"}]},"node_modules/b":{"version":"1.0.0","resolved":"https://example.test/b.tgz","integrity":"sha512-Yg==","os":[if std::env::consts::OS == "linux" {"darwin"} else {"linux"}]}}});
        fs::write(root.path().join("package-lock.json"), lock.to_string()).unwrap();
        let graph = struo_frontend::load_graph_workspace(root.path()).unwrap();
        if required {
            assert!(graph
                .iter()
                .flat_map(|target| &target.diagnostics)
                .any(|diagnostic| diagnostic.code == "javascript.lockfile_incomplete"));
        } else {
            assert!(
                graph.iter().all(|target| target.diagnostics.is_empty()),
                "{graph:?}"
            );
            assert!(graph
                .iter()
                .all(|target| target.kind != "javascript_package"));
        }
    }
}

#[test]
fn registry_configuration_selects_the_tarball_mirror() {
    for newline in ["\n", "\r", "\r\n"] {
        let workspace = workspace("pnpm");
        fs::write(
            workspace.path().join(".npmrc"),
            format!("save=true{newline}registry=https://mirror.example/npm{newline}@types:registry=https://types.example/{newline}"),
        )
        .unwrap();
        let graph = load(&workspace);
        let url = |id: &str| {
            string_attr(graph.iter().find(|t| t.label.id == id).unwrap(), "url").to_string()
        };
        assert_eq!(
            url("js.is-number@6.0.0"),
            "https://mirror.example/npm/is-number/-/is-number-6.0.0.tgz"
        );
        assert_eq!(
            url("js.@types+is-number@7.0.5"),
            "https://types.example/@types/is-number/-/is-number-7.0.5.tgz"
        );
        for package in graph
            .iter()
            .filter(|target| target.kind == "javascript_package")
        {
            let AttrValue::Map(inventory) = &package.attrs["_dependency_inventory"] else {
                panic!("missing private package inventory")
            };
            assert!(!inventory.contains_key("osv_ecosystem"));
            assert!(!format!("{inventory:?}").contains("example"));
        }
    }
}

#[test]
fn a_manifest_the_lockfile_does_not_cover_is_reported_with_the_native_repair() {
    for (manager, repair) in [
        ("pnpm", "pnpm install --lockfile-only"),
        ("npm", "npm install --package-lock-only"),
        ("bun", "bun install --lockfile-only"),
        ("yarn1", "yarn install"),
        ("berry", "yarn install --mode=update-lockfile"),
    ] {
        let workspace = workspace(manager);
        let manifest = workspace.path().join("packages/b/package.json");
        let mut contents: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        contents["dependencies"]["left-pad"] = serde_json::json!("^1.3.0");
        fs::write(&manifest, contents.to_string()).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let owner = graph
            .iter()
            .find(|target| target.label.id == "deps")
            .unwrap();
        let diagnostic = owner
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "javascript.lockfile_stale")
            .unwrap_or_else(|| panic!("{manager}: {:?}", owner.diagnostics));
        assert!(
            diagnostic.message.contains("packages/b"),
            "{manager}: {}",
            diagnostic.message
        );
        assert!(
            diagnostic.message.contains("left-pad"),
            "{manager}: {}",
            diagnostic.message
        );
        assert!(
            diagnostic
                .repairs
                .iter()
                .any(|repair_text| repair_text.contains(repair)),
            "{manager}: {:?}",
            diagnostic.repairs
        );
    }
}

#[test]
fn packages_for_another_platform_are_left_out() {
    let workspace = workspace("npm");
    let lock = workspace.path().join("package-lock.json");
    let text = fs::read_to_string(&lock).unwrap().replace(
        "\"node_modules/kind-of\": {",
        "\"node_modules/kind-of\": {\n      \"os\": [\"aix\"],\n      \"optional\": true,",
    );
    fs::write(&lock, text).unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let owner = graph
        .iter()
        .find(|target| target.label.id == "deps")
        .unwrap();
    assert!(owner
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "javascript.lockfile_incomplete"));
}

#[test]
fn missing_required_snapshots_and_unapplied_patches_are_errors() {
    for (old, new, code) in [
        (
            "  is-even@1.0.0:\n    dependencies:",
            "  absent@1.0.0:\n    dependencies:",
            "javascript.lockfile_incomplete",
        ),
        (
            "settings:",
            "patchedDependencies:\n  is-even@1.0.0:\n    path: patches/is-even.patch\n    hash: deadbeef\nsettings:",
            "javascript.unsupported_source",
        ),
    ] {
        let workspace = workspace("pnpm");
        let path = workspace.path().join("pnpm-lock.yaml");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(old));
        fs::write(&path, text.replace(old, new)).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let owner = graph
            .iter()
            .find(|target| target.label.id == "deps")
            .unwrap();
        assert!(
            owner
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "{:?}",
            owner.diagnostics
        );
    }
}

#[test]
fn removed_declarations_are_stale_too() {
    for manager in ["pnpm", "npm", "bun", "berry"] {
        let workspace = workspace(manager);
        let path = workspace.path().join("packages/b/package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["dependencies"] = serde_json::json!({});
        fs::write(&path, manifest.to_string()).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let owner = graph
            .iter()
            .find(|target| target.label.id == "deps")
            .unwrap();
        assert!(
            owner
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "javascript.lockfile_stale"),
            "{manager}: {:?}",
            owner.diagnostics
        );
    }
}

#[test]
fn layouts_own_the_manifests_in_their_closure_without_keying_fetches_on_the_lock() {
    let workspace = workspace("pnpm");
    let graph = load(&workspace);
    let layout = graph
        .iter()
        .find(|target| target.label.id == "packages+b.node_modules")
        .unwrap();
    let Some(AttrValue::List(inputs)) = layout.attrs.get("_affected_srcs") else {
        panic!("layout must own its native resolution inputs");
    };
    let inputs = inputs
        .iter()
        .filter_map(AttrValue::as_str)
        .collect::<BTreeSet<_>>();
    assert!(inputs.contains("pnpm-lock.yaml"));
    assert!(inputs.contains("packages/b/package.json"));
    assert!(!inputs.contains("packages/a/package.json"));
    for target in graph
        .iter()
        .filter(|target| target.kind == "javascript_package")
    {
        assert!(target.srcs.is_empty());
    }
}

#[test]
fn bun_nondefault_registry_url_is_used_verbatim() {
    let workspace = workspace("bun");
    let path = workspace.path().join("bun.lock");
    let text = fs::read_to_string(&path).unwrap();
    let old = "[\"is-number@6.0.0\", \"\",";
    assert!(text.contains(old));
    fs::write(
        &path,
        text.replace(
            old,
            "[\"is-number@6.0.0\", \"https://private.example/packages/number.tgz\",",
        ),
    )
    .unwrap();
    let graph = load(&workspace);
    let target = graph
        .iter()
        .find(|target| {
            target.kind.as_str() == "javascript_package"
                && string_attr(target, "package_name") == "is-number"
                && string_attr(target, "version") == "6.0.0"
        })
        .unwrap();
    assert_eq!(
        string_attr(target, "url"),
        "https://private.example/packages/number.tgz"
    );
}

#[test]
fn missing_optional_snapshot_is_not_a_platform_exclusion() {
    let workspace = workspace("pnpm");
    let path = workspace.path().join("pnpm-lock.yaml");
    let text = fs::read_to_string(&path).unwrap().replace(
        "  is-even@1.0.0:\n    dependencies:\n      is-odd: 0.1.2",
        "  is-even@1.0.0:\n    optionalDependencies:\n      absent: 9.0.0",
    );
    assert!(text.contains("absent: 9.0.0"));
    fs::write(&path, text).unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let owner = graph
        .iter()
        .find(|target| target.label.id == "deps")
        .unwrap();
    assert!(owner
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "javascript.lockfile_incomplete"));
}

#[test]
fn pnpm_workspace_version_and_dependency_classification_are_validated() {
    for (version, range, optional, expected) in [
        ("1.4.0", "^1.0.0", false, false),
        ("2.0.0", "^1.0.0", false, true),
        ("1.4.0", "^1.0.0", true, true),
        ("1.4.0+build.2", "^1.0.0", false, false),
        ("1.4.0-beta.1", "^1.0.0", false, true),
        ("1.4.0-beta.1", "^1.4.0-beta.0", false, false),
        ("1.4.0-beta.1", "*", false, false),
        ("1.4.0-beta.1", "^", false, false),
    ] {
        let workspace = workspace("pnpm");
        let path = workspace.path().join("packages/a/package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["dependencies"]["b"] = serde_json::json!(format!("workspace:{range}"));
        if optional {
            manifest["dependencies"]
                .as_object_mut()
                .unwrap()
                .remove("b");
            manifest["optionalDependencies"] =
                serde_json::json!({"b": format!("workspace:{range}")});
        }
        fs::write(path, manifest.to_string()).unwrap();
        let path = workspace.path().join("pnpm-lock.yaml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap().replace(
                "specifier: workspace:*",
                &format!("specifier: workspace:{range}"),
            ),
        )
        .unwrap();
        let path = workspace.path().join("packages/b/package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["version"] = serde_json::json!(version);
        fs::write(path, manifest.to_string()).unwrap();
        let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
        let owner = graph
            .iter()
            .find(|target| target.label.id == "deps")
            .unwrap();
        assert_eq!(
            owner
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "javascript.lockfile_stale"),
            expected,
            "{version}, optional={optional}: {:?}",
            owner.diagnostics
        );
    }
}

#[test]
fn berry_does_not_take_a_peer_from_an_unrelated_workspace() {
    let workspace = workspace("berry");
    for (member, add) in [("", true), ("packages/a/", false)] {
        let path = workspace.path().join(format!("{member}package.json"));
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        if add {
            manifest["dependencies"]["use-sync-external-store"] = serde_json::json!("1.7.0");
        } else {
            manifest["dependencies"]
                .as_object_mut()
                .unwrap()
                .remove("use-sync-external-store");
        }
        fs::write(path, manifest.to_string()).unwrap();
    }
    let path = workspace.path().join("yarn.lock");
    let mut lock: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    lock["a@workspace:packages/a"]["dependencies"]
        .as_mapping_mut()
        .unwrap()
        .remove(serde_yaml::Value::String("use-sync-external-store".into()));
    lock["root@workspace:."]["dependencies"]["use-sync-external-store"] =
        serde_yaml::Value::String("npm:1.7.0".into());
    fs::write(path, serde_yaml::to_string(&lock).unwrap()).unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let owner = graph
        .iter()
        .find(|target| target.label.id == "deps")
        .unwrap();
    assert!(
        owner
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "javascript.yarn_peer_context"),
        "{:?}",
        owner.diagnostics
    );
}

#[test]
fn berry_accepts_parent_self_and_peer_with_default_providers() {
    for parent_self in [true, false] {
        let workspace = workspace("berry");
        let path = workspace.path().join("packages/a/package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let removed = if parent_self {
            "use-sync-external-store"
        } else {
            "react"
        };
        manifest["dependencies"]
            .as_object_mut()
            .unwrap()
            .remove(removed);
        fs::write(path, manifest.to_string()).unwrap();
        let path = workspace.path().join("yarn.lock");
        let mut lock: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        lock["a@workspace:packages/a"]["dependencies"]
            .as_mapping_mut()
            .unwrap()
            .remove(serde_yaml::Value::String(removed.into()));
        if parent_self {
            lock["react@npm:18.3.1"]["dependencies"]["use-sync-external-store"] =
                serde_yaml::Value::String("npm:1.7.0".into());
        } else {
            lock["use-sync-external-store@npm:1.7.0"]["dependencies"]["react"] =
                serde_yaml::Value::String("npm:18.3.1".into());
        }
        fs::write(path, serde_yaml::to_string(&lock).unwrap()).unwrap();
        let graph = load(&workspace);
        let closure = locked_closure(&graph, "packages+a.node_modules");
        assert!(closure.contains("react@18.3.1"));
        assert!(closure.contains("use-sync-external-store@1.7.0"));
    }
}

#[test]
fn bun_patches_are_not_silently_ignored() {
    let workspace = workspace("bun");
    let path = workspace.path().join("bun.lock");
    let text = fs::read_to_string(&path).unwrap().replacen(
        '{',
        "{\n  \"patchedDependencies\": {\"is-number@6.0.0\": \"patches/number.patch\"},",
        1,
    );
    fs::write(path, text).unwrap();
    let graph = struo_frontend::load_graph_workspace(workspace.path()).unwrap();
    let owner = graph
        .iter()
        .find(|target| target.label.id == "deps")
        .unwrap();
    assert!(owner
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "javascript.unsupported_source"));
}

#[test]
fn javascript_test_actions_exclude_installer_state_but_keep_package_code() {
    let workspace = TempDir::new().unwrap();
    let files = [
        ("node_modules/vitest/vitest.mjs", "console.log('1.0.0');"),
        ("node_modules/vitest/package.json", "{}"),
        ("node_modules/.modules.yaml", "storeDir: /checkout"),
        ("node_modules/.pnpm-workspace-state-v1.json", "{}"),
        ("node_modules/.vite/results.json", "{}"),
        ("node_modules/.cache/generated.js", "cached"),
        ("src/.vite/important.js", "source"),
        ("test.js", "test"),
    ];
    for (file, content) in files {
        let path = workspace.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    fs::write(workspace.path().join("struo.toml"), "[[target]]\nname = 'test'\nkind = 'vitest_test'\nsrcs = ['test.js']\n[target.attrs]\ndata = ['node_modules/**/*', 'src/**/*']\n").unwrap();
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(workspace.path()).unwrap();
    let graph = engine.load_graph_workspace(workspace.path()).unwrap();
    let target = graph
        .iter()
        .find(|target| target.label.id == "test")
        .unwrap();
    let result = engine
        .analyze_target_capability(target, workspace.path(), &[], "test")
        .unwrap();
    let action = result
        .actions
        .iter()
        .find(|action| !action.argv.is_empty())
        .unwrap();
    let inputs = action
        .inputs
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    for file in [
        "test.js",
        "node_modules/vitest/vitest.mjs",
        "src/.vite/important.js",
    ] {
        assert!(
            inputs.contains(file),
            "missing real input {file}: {inputs:?}"
        );
    }
    for file in [
        "node_modules/.modules.yaml",
        "node_modules/.pnpm-workspace-state-v1.json",
        "node_modules/.vite/results.json",
        "node_modules/.cache/generated.js",
    ] {
        assert!(!inputs.contains(file), "volatile state {file}");
        assert!(!result.provider["test_discovery_inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input == file));
    }
}

fn analyze_pnpm_policy_layout(
    root: &Path,
) -> anyhow::Result<struo_frontend::analysis::AnalysisResult> {
    let targets = struo_frontend::load_toml_str(
        "struo.toml",
        "[[target]]\nname = 'layout'\nkind = 'javascript_node_modules'\n[target.attrs]\npackage_manager = 'pnpm'\n",
    )?;
    let engine = struo_frontend::analysis::AnalysisEngine::for_workspace(root)?;
    let graph = engine.load_graph_workspace_from_targets(root, targets)?;
    engine.analyze_target_capability(&graph[0], root, &[], "build")
}

#[test]
fn pnpm_layout_exposes_only_validated_regular_policy_files() {
    let workspace = TempDir::new().unwrap();
    let analyze = || analyze_pnpm_policy_layout(workspace.path());
    assert_eq!(
        analyze().unwrap().provider["javascript_sources"],
        serde_json::json!([])
    );
    fs::write(
        workspace.path().join("pnpm-workspace.yaml"),
        "enablePrePostScripts: false\n",
    )
    .unwrap();
    fs::write(
        workspace.path().join(".npmrc"),
        "enable-pre-post-scripts=true\n",
    )
    .unwrap();
    assert_eq!(
        analyze().unwrap().provider["javascript_sources"],
        serde_json::json!(["pnpm-workspace.yaml", ".npmrc"])
    );
    fs::write(
        workspace.path().join(".npmrc"),
        "//registry.example/:_authToken=private\n",
    )
    .unwrap();
    assert!(analyze()
        .unwrap_err()
        .to_string()
        .contains("authentication tokens or passwords"));
    fs::remove_file(workspace.path().join(".npmrc")).unwrap();
    fs::create_dir(workspace.path().join(".npmrc")).unwrap();
    assert!(analyze().unwrap_err().to_string().contains("regular file"));
    fs::remove_dir(workspace.path().join(".npmrc")).unwrap();
    #[cfg(unix)]
    {
        let outside = TempDir::new().unwrap();
        let source = outside.path().join("policy");
        fs::write(&source, "enable-pre-post-scripts=false\n").unwrap();
        std::os::unix::fs::symlink(&source, workspace.path().join(".npmrc")).unwrap();
        assert!(analyze().unwrap_err().to_string().contains("regular file"));
        fs::remove_file(source).unwrap();
        assert!(analyze().unwrap_err().to_string().contains("regular file"));
    }
}

#[test]
fn pnpm_policy_rejects_credential_url_authorities() {
    let mut accepted = Vec::new();
    for (path, contents) in [
        (
            ".npmrc",
            "enable-pre-post-scripts=false\nhttps-proxy=http://alice:s3cret@proxy.example:8080\n",
        ),
        (
            "pnpm-workspace.yaml",
            "enablePrePostScripts: false\nhttpsProxy: 'http://alice:s3cret@proxy.example:8080'\n",
        ),
        (".npmrc", "proxy=//alice:s3cret@proxy.example:8080\n"),
        (
            "pnpm-workspace.yaml",
            "{enablePrePostScripts: false, registry: 'https://registry.example', httpsProxy: 'https://alice:s3cret@proxy.example'}\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: \"http://alice:s3cret\\u0040proxy.example:8080\"\n",
        ),
        (
            ".npmrc",
            "https-proxy=\"http://alice:s3cret\\u0040proxy.example:8080\"\n",
        ),
        (".npmrc", "\"\\u005fpassword\"=\"s3cret\"\n"),
        ("pnpm-workspace.yaml", "\"\\u005fpassword\": \"s3cret\"\n"),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: \"http:\\/\\/alice:s3cret\\u0040proxy.example\"\n",
        ),
        (
            ".npmrc",
            "https-proxy=\"http:\\/\\/alice:s3cret\\u0040proxy.example\"\n",
        ),
        (
            ".npmrc",
            "https-proxy=\"http://alice:two words@proxy.example\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'http://alice:two words@proxy.example'\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'http://ali\"ce:s3cret@proxy.example'\n",
        ),
        (
            ".npmrc",
            "https-proxy=alice:s3cret@proxy.example:8080\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'http:alice:s3cret@proxy.example'\n",
        ),
        (
            ".npmrc",
            "https-proxy=\"\\n//alice:s3cret@proxy.example\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: \"\\t//alice:s3cret@proxy.example\"\n",
        ),
        (
            ".npmrc",
            "https-proxy=socks5://alice:s3cret\\@proxy.example:1080\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'socks5://alice:s3cret\\@proxy.example:1080'\n",
        ),
        (".npmrc", "registry=//alice:s3cret@proxy.example\n"),
        (
            "pnpm-workspace.yaml",
            "registry: '//alice:s3cret@proxy.example'\n",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        match analyze_pnpm_policy_layout(workspace.path()) {
            Ok(_) => accepted.push(path),
            Err(error) => {
                let diagnostic = error.to_string();
                assert!(diagnostic.contains("authentication tokens or passwords"));
                assert!(!diagnostic.contains("s3cret"));
            }
        }
    }
    assert!(accepted.is_empty(), "credential URL accepted: {accepted:?}");
}

#[test]
fn pnpm_policy_rejects_invalid_proxy_urls_without_leaking_values() {
    for (path, contents) in [
        (
            ".npmrc",
            "https-proxy=https://alice:s3cret@proxy.example:invalid\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'https://alice:s3cret@proxy.example:invalid'\n",
        ),
        (".npmrc", "https-proxy=//proxy.example/path://other\n"),
        (
            ".npmrc",
            "https-proxy=http://alice:s3cret\\@proxy.example\n",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        let diagnostic = analyze_pnpm_policy_layout(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(
            diagnostic.contains("configuration URL is invalid"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("s3cret"));
        assert!(!diagnostic.contains("proxy.example"));
        assert!(!diagnostic.contains("invalid port number"));
        assert!(!diagnostic.contains("relative URL without a base"));
    }
}

#[test]
fn pnpm_policy_accepts_scoped_names_and_url_paths_and_queries() {
    let mut rejected = Vec::new();
    for (path, contents) in [
        (".npmrc", "registry=https://registry.example/path/@scope\n"),
        (
            "pnpm-workspace.yaml",
            "registry: 'https://registry.example/path/@scope'\nenablePrePostScripts: false\n",
        ),
        (
            ".npmrc",
            "registry=https://registry.npmjs.org\n@scope:registry=https://registry.example\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: https://registry.npmjs.org\ncatalog:\n  '@types/node': ^22\n",
        ),
        (".npmrc", "registry=https://registry.example?user=@scope\n"),
        (
            "pnpm-workspace.yaml",
            "registry: https://registry.example?user=@scope\n",
        ),
        (
            ".npmrc",
            "registry=\"https:\\/\\/registry.example\\u002f@scope\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: \"https:\\/\\/registry.example\\u002f@scope\"\n",
        ),
        (".npmrc", "# example=\"C:\\company\\ca.pem\"\n"),
        (".npmrc", "cafile=\"C:\\company\\ca.pem\"\n"),
        (".npmrc", "https-proxy=http:/alice:s3cret@proxy.example\n"),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'http:/alice:s3cret@proxy.example'\n",
        ),
        (
            ".npmrc",
            "https-proxy=\"http:\\t//alice:s3cret@proxy.example\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: \"http:\\t//alice:s3cret@proxy.example\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "catalog:\n  proxy: npm:foo@1.0.0\n  '@types/node': ^22\n",
        ),
        (".npmrc", "https-proxy=http://alice\\@proxy.example\n"),
        (
            "pnpm-workspace.yaml",
            "httpsProxy: 'http://alice\\@proxy.example'\n",
        ),
        (".npmrc", "https-proxy=\n"),
        ("pnpm-workspace.yaml", "httpsProxy: ''\n"),
        (".npmrc", "registry=//registry.example/path/@scope\n"),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        if analyze_pnpm_policy_layout(workspace.path()).is_err() {
            rejected.push(contents);
        }
    }
    assert!(
        rejected.is_empty(),
        "credential-free URL rejected: {rejected:?}"
    );
}

#[test]
fn pnpm_policy_rejects_malformed_registry_urls_without_leaking_values() {
    for (path, contents) in [
        (
            ".npmrc",
            "registry=https://alice:s3cret@registry.example:invalid\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: 'https://alice:s3cret@registry.example:invalid'\n",
        ),
        (
            ".npmrc",
            "@scope:registry=https://alice:s3cret@registry.example:invalid\n",
        ),
        (
            "pnpm-workspace.yaml",
            "'@scope:registry': 'https://alice:s3cret@registry.example:invalid'\n",
        ),
        (
            ".npmrc",
            "registry=\"https://alice:s3cret\\u0040registry.example:invalid\"\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: \"https://alice:s3cret\\u0040registry.example:invalid\"\n",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        let diagnostic = analyze_pnpm_policy_layout(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(
            diagnostic.contains("configuration URL is invalid"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("s3cret"));
        assert!(!diagnostic.contains("registry.example"));
        assert!(!diagnostic.contains("invalid port number"));
    }
}

#[test]
fn pnpm_policy_rejects_malformed_special_scheme_registry_values() {
    for value in [
        "http:alice:s3cret@registry.example:invalid",
        "http:/alice:s3cret@registry.example:invalid",
        "http:\t//alice:s3cret@registry.example:invalid",
        "https:////alice:s3cret@registry.example:invalid",
        r"https:\\alice:s3cret@registry.example:invalid",
    ] {
        for path in [".npmrc", "pnpm-workspace.yaml"] {
            for (candidate, expected) in [
                (value.to_owned(), "configuration URL is invalid"),
                (
                    value.replace(":invalid", ":8080"),
                    "authentication tokens or passwords",
                ),
            ] {
                let workspace = TempDir::new().unwrap();
                let quoted = serde_json::to_string(&candidate).unwrap();
                let contents = if path == ".npmrc" {
                    format!("registry={quoted}\n")
                } else {
                    format!("registry: {quoted}\n")
                };
                fs::write(workspace.path().join(path), contents).unwrap();
                let diagnostic = analyze_pnpm_policy_layout(workspace.path())
                    .unwrap_err()
                    .to_string();
                assert!(diagnostic.contains(expected), "{diagnostic}");
                assert!(!diagnostic.contains("s3cret"));
                assert!(!diagnostic.contains("registry.example"));
                assert!(!diagnostic.contains("invalid port number"));
            }
        }
    }
}

#[test]
fn pnpm_policy_preserves_inert_url_comments_but_rejects_commented_secrets() {
    for contents in [
        "# https-proxy=http://proxy.example:PORT\n",
        "; https-proxy=http://proxy.example:PORT\n",
        "# registry=https://registry.example:PORT\n",
        "# https-proxy=proxy.example:PORT\n",
        "# example=\"C:\\company\\ca.pem\"\n",
        "# https-proxy=http://proxy.example:PORT/path/@scope\n",
        "# registry=https://registry.example:PORT?user=@scope\n",
        "# registry=https://registry.example:invalid\\path\\@scope\n",
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(".npmrc"), contents).unwrap();
        analyze_pnpm_policy_layout(workspace.path()).unwrap();
    }
    for contents in [
        "# https-proxy=http://alice:s3cret@proxy.example:8080\n",
        "; https-proxy=alice:s3cret@proxy.example:8080\n",
        "# registry=https://alice:s3cret@registry.example:8080\n",
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(".npmrc"), contents).unwrap();
        let diagnostic = analyze_pnpm_policy_layout(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(diagnostic.contains("authentication tokens or passwords"));
        assert!(!diagnostic.contains("s3cret"));
    }
}

#[test]
fn pnpm_policy_refuses_malformed_active_urls_but_preserves_catalogs_and_valid_paths() {
    for (path, contents) in [
        (".npmrc", "registry=https://registry.example:invalid\n"),
        (
            "pnpm-workspace.yaml",
            "registry: 'https://registry.example:invalid'\n",
        ),
        (
            ".npmrc",
            "registry=https://registry.example:invalid/path/@scope\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: 'https://registry.example:invalid?user=@scope'\n",
        ),
        (
            ".npmrc",
            "registry=https://registry.example:invalid\\path\\@scope\n",
        ),
        (
            "pnpm-workspace.yaml",
            "registry: {url: 'https://registry.example'}\n",
        ),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        let diagnostic = analyze_pnpm_policy_layout(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(
            diagnostic.contains("configuration URL is invalid"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("registry.example"));
        assert!(!diagnostic.contains("invalid port number"));
    }
    for (path, contents) in [
        (
            ".npmrc",
            "registry=https://registry.example:8443\\path\\@scope\n",
        ),
        (
            "pnpm-workspace.yaml",
            "catalog:\n  registry: npm:foo@1.0.0\n  '@types/node': ^22\n",
        ),
        ("pnpm-workspace.yaml", "httpsProxy: false\n"),
    ] {
        let workspace = TempDir::new().unwrap();
        fs::write(workspace.path().join(path), contents).unwrap();
        analyze_pnpm_policy_layout(workspace.path()).unwrap();
    }
}

#[test]
fn berry_policy_requires_valid_active_urls_and_preserves_auth_guards() {
    for (setting, expected) in [
        ("npmRegistryServer: 'http:alice:s3cret@registry.example:invalid'", "configuration URL is invalid"),
        ("httpProxy: 'http://alice:s3cret@proxy.example:invalid'", "configuration URL is invalid"),
        ("npmScopes:\n  scope:\n    npmRegistryServer: 'https://alice:s3cret@registry.example:invalid'", "configuration URL is invalid"),
        ("networkSettings:\n  '*.example':\n    httpsProxy: 'http://alice:s3cret@proxy.example:invalid'", "configuration URL is invalid"),
        ("npmAuthToken: s3cret", "authentication tokens or passwords"),
        ("npmRegistries:\n  '//registry.example':\n    npmAuthIdent: s3cret", "authentication tokens or passwords"),
    ] {
        let workspace = workspace("berry");
        fs::write(workspace.path().join(".yarnrc.yml"), format!("nodeLinker: node-modules\n{setting}\n")).unwrap();
        let diagnostic = struo_frontend::load_graph_workspace(workspace.path())
            .unwrap_err()
            .to_string();
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert!(!diagnostic.contains("s3cret"));
        assert!(!diagnostic.contains("invalid port number"));
    }
    for setting in [
        "npmRegistryServer: 'https://registry.example:8443\\path\\@scope'",
        "httpProxy: 'http://proxy.example:8080'",
        "# httpProxy: 'http://proxy.example:PORT'",
        "# npmRegistryServer: 'https://registry.example:PORT'",
    ] {
        let workspace = workspace("berry");
        fs::write(
            workspace.path().join(".yarnrc.yml"),
            format!("nodeLinker: node-modules\n{setting}\n"),
        )
        .unwrap();
        load(&workspace);
    }
}
