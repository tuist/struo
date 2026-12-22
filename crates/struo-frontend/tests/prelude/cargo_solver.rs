use super::*;
use std::fmt::Write;

#[path = "cargo_solver/lock_policy.rs"]
mod lock_policy;

#[path = "cargo_solver/lock_references.rs"]
mod lock_references;

#[path = "cargo_solver/manifest.rs"]
mod manifest;

#[path = "cargo_solver/rust_version.rs"]
mod rust_version;

#[path = "cargo_solver/registry.rs"]
mod registry;

#[path = "cargo_solver/workspace_locks.rs"]
mod workspace_locks;

fn solve(source: &str) -> String {
    let prelude = [
        include_str!("../../prelude/common.star"),
        include_str!("../../prelude/cargo_versions.star"),
        include_str!("../../prelude/cargo_lock_policy.star"),
        include_str!("../../prelude/cargo_solver.star"),
        include_str!("../../prelude/cargo_features.star"),
    ]
    .join("\n");
    eval_prelude_source_to_repr(format!("{prelude}\n{source}")).unwrap()
}

#[test]
fn cargo_solver_backtracks_instead_of_duplicating_compatible_versions() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
packages = [
    {"name": "left", "version": "1.0.0", "source": source, "dependencies": [{"name": "common", "req": "^1", "source": source}]},
    {"name": "right", "version": "1.0.0", "source": source, "dependencies": [{"name": "common", "req": "=1.2.0", "source": source}]},
    {"name": "common", "version": "1.2.0", "source": source},
    {"name": "common", "version": "1.9.0", "source": source},
]
roots = [{"name": "right", "req": "1", "source": source}, {"name": "left", "req": "1", "source": source}]
answer = _cargo_resolve_versions(roots, packages)
result = repr((answer["status"], [(p["name"], p["version"]) for p in answer["packages"]]))
"#,
    );
    assert_eq!(
        result,
        r#"("resolved", [("common", "1.2.0"), ("left", "1.0.0"), ("right", "1.0.0")])"#
    );
}

/// `gate` needs `leaf` only because the newest `user` turns on its feature, so
/// the conflict over `leaf` is settled by an older `user`.
#[test]
fn cargo_solver_reconsiders_the_crate_that_enabled_a_conflicting_feature() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
packages = [
    {"name": "gate", "version": "1.0.0", "source": source, "features": {"extra": ["dep:leaf"]}, "dependencies": [{"name": "leaf", "req": "=1.0.0", "source": source, "optional": True}]},
    {"name": "leaf", "version": "1.0.0", "source": source},
    {"name": "leaf", "version": "1.1.0", "source": source},
    {"name": "user", "version": "1.0.0", "source": source, "dependencies": [{"name": "gate", "req": "1", "source": source}]},
    {"name": "user", "version": "1.1.0", "source": source, "dependencies": [{"name": "gate", "req": "1", "source": source, "features": ["extra"]}]},
]
roots = [{"name": name, "req": req, "source": source} for name, req in [("user", "1"), ("gate", "1"), ("leaf", "=1.1.0")]]
answer = _cargo_resolve_versions(roots, packages, activate_features = True)
result = repr((answer["status"], [(p["name"], p["version"]) for p in answer.get("packages", [])]))
"#,
    );
    assert_eq!(
        result,
        r#"("resolved", [("gate", "1.0.0"), ("leaf", "1.1.0"), ("user", "1.0.0")])"#
    );
}

#[test]
fn cargo_solver_applies_matching_patches_and_versionless_requirements_like_native_cargo() {
    let result = solve(
        r#"
source = "registry+https://github.com/rust-lang/crates.io-index"
patched = "path+/ws/serde"
mock = "path+/ws/mock"
packages = [
    {"name": "json", "version": "1.0.0", "source": source, "dependencies": [{"name": "serde", "req": "^1.0.100", "source": source}]},
    {"name": "legacy", "version": "1.0.0", "source": source, "dependencies": [{"name": "serde", "req": "^2", "source": source}]},
    {"name": "serde", "version": "1.0.200", "source": source},
    {"name": "serde", "version": "2.0.0", "source": source},
    {"name": "serde", "version": "1.0.150", "source": patched, "patch_sources": [source]},
    {"name": "mock", "version": "0.1.0-beta.3", "source": mock},
]
roots = [
    {"name": "json", "req": "1", "source": source},
    {"name": "legacy", "req": "1", "source": source},
    {"name": "mock", "req": "*", "source": mock, "any_version": True},
]
answer = _cargo_resolve_versions(roots, packages)
explicit = _cargo_resolve_versions([{"name": "mock", "req": "*", "source": mock}], packages)
result = repr((answer["status"], [(p["name"], p["version"], p["source"]) for p in answer["packages"]], explicit["status"]))
"#,
    );
    // A patch whose version matches replaces the newer registry release; a
    // request it does not match still selects the registry. A path
    // dependency without a version matches a prerelease, while an explicit
    // `*` does not.
    assert_eq!(
        result,
        r#"("resolved", [("json", "1.0.0", "registry+https://github.com/rust-lang/crates.io-index"), ("legacy", "1.0.0", "registry+https://github.com/rust-lang/crates.io-index"), ("mock", "0.1.0-beta.3", "path+/ws/mock"), ("serde", "1.0.150", "path+/ws/serde"), ("serde", "2.0.0", "registry+https://github.com/rust-lang/crates.io-index")], "conflict")"#
    );
}

#[test]
fn cargo_solver_prefers_lock_pins_but_updates_incompatible_requirements() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
packages = [{"name": "dep", "version": v, "source": source, "yanked": v == "1.2.0"} for v in ["1.2.0", "1.9.0", "2.0.0"]]
locked = [{"name": "dep", "version": "1.2.0", "source": source}]
answers = [_cargo_resolve_versions([{"name": "dep", "req": req, "source": source}], packages, locked = pins) for req, pins in [("1", locked), ("^1.5", locked), ("*", []), ("=1.2.0", [])]]
result = repr([(a["status"], [p["version"] for p in a.get("packages", [])]) for a in answers])
"#,
    );
    assert_eq!(
        result,
        r#"[("resolved", ["1.2.0"]), ("resolved", ["1.9.0"]), ("resolved", ["2.0.0"]), ("conflict", [])]"#
    );
}

#[test]
fn cargo_solver_preserves_source_identity_and_incompatible_versions() {
    let result = solve(
        r#"
sources = ["registry+https://example.com/index", "git+https://example.com/repo#0123456789012345678901234567890123456789", "path+workspace/member"]
packages = [{"name": "dep", "version": v, "source": s} for s in sources for v in ["0.0.1", "0.0.2", "0.2.0", "0.3.0", "1.0.0", "2.0.0"]]
roots = [{"name": "dep", "req": "=" + v, "source": sources[0]} for v in ["0.0.1", "0.0.2", "0.2.0", "0.3.0", "1.0.0", "2.0.0"]] + [{"name": "dep", "req": "=1.0.0", "source": s} for s in sources[1:]]
before = repr((roots, packages))
answer = _cargo_resolve_versions(roots, packages)
again = _cargo_resolve_versions(roots, list(reversed(packages)))
result = repr((answer["status"], len(answer["packages"]), len(answer["roots"]), answer == again, before == repr((roots, packages))))
"#,
    );
    assert_eq!(result, r#"("resolved", 8, 8, True, True)"#);
}

#[test]
fn cargo_solver_backtracks_across_links_and_cycles_without_retaining_dead_edges() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
root = {"name": "driver", "req": "1", "source": source}
packages = [
    {"name": "driver", "version": "1.0.0", "source": source, "links": "native", "dependencies": []},
    {"name": "driver", "version": "1.1.0", "source": source, "links": "native", "dependencies": [{"name": "helper", "req": "1", "source": source}]},
    {"name": "driver", "version": "1.2.0", "source": source, "dependencies": [{"name": "driver", "req": "1", "source": source}]},
    {"name": "helper", "version": "1.0.0", "source": source, "links": "native"},
]
answer = _cargo_resolve_versions([root], packages)
result = repr((answer["status"], [(p["name"], p["version"], p["dependencies"]) for p in answer["packages"]]))
"#,
    );
    assert_eq!(result, r#"("resolved", [("driver", "1.0.0", [])])"#);
}

#[test]
fn cargo_solver_reports_search_exhaustion_separately_from_conflict() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
root = {"name": "dep", "req": "1", "source": source}
packages = [{"name": "dep", "version": "1.0.0", "source": source}]
limited = _cargo_resolve_versions([root], packages, max_steps = 1)
conflict = _cargo_resolve_versions([dict(root, req = "2")], packages)
result = repr((limited["status"], limited["diagnostic"]["code"], conflict["status"], conflict["diagnostic"]["target"]))
"#,
    );
    assert_eq!(
        result,
        r#"("limit", "cargo.resolve.limit", "conflict", "dep")"#
    );
}

#[test]
fn cargo_solver_budget_charges_distinct_paths_without_recharging_references() {
    let result = solve(
        r#"
prefix = "path+/" + "checkout/" * 20
package = {"name": "dep", "version": "1.0.0", "source": prefix + "dep"}
root = {"name": "dep", "req": "1", "source": package["source"]}
locked = [dict(package, source = "")]
repeated = _cargo_resolve_versions([root, root], [package], locked = locked, local_packages = [package], max_work = 350)
other = dict(package, name = "other", source = prefix + "other")
distinct = _cargo_resolve_versions([root, dict(root, name = "other", source = other["source"])], [package, other], max_work = 350)
result = repr((repeated["status"], [p["source"] == root["source"] for p in repeated.get("packages", [])], distinct["diagnostic"]["code"]))
"#,
    );
    assert_eq!(result, r#"("resolved", [True], "cargo.resolve.limit")"#);
}

#[test]
fn cargo_solver_shares_only_the_workspace_path_prefix() {
    let result = solve(
        r#"
workspace = "/" + "checkout/" * 20 + "ws"
def resolve(second_source, root, max_work):
    packages = [
        {"name": "app", "version": "1.0.0", "source": "path+" + workspace},
        {"name": "lib", "version": "1.0.0", "source": second_source},
    ]
    roots = [{"name": p["name"], "source": p["source"]} for p in packages]
    return _cargo_resolve_versions(roots, packages, locked = [dict(p, source = "") for p in packages], local_packages = packages, workspace_root = root, max_work = max_work)

inside = "path+" + workspace + "/lib"
outside = "path+" + workspace + "-other/lib"
budget = 430
shared = resolve(inside, workspace, budget)
baseline = resolve(inside, None, 1000)
result = repr((shared["status"], shared == baseline, resolve(inside, None, budget)["status"], resolve(outside, workspace, budget)["status"], resolve(inside, workspace, 100)["status"]))
"#,
    );
    assert_eq!(result, r#"("resolved", True, "limit", "limit", "limit")"#);
}

fn solve_snapshot(
    roots: &serde_json::Value,
    packages: &serde_json::Value,
    locked: &serde_json::Value,
) -> serde_json::Value {
    serde_json::from_str(&solve(&format!(
        "result = _json_encode(_cargo_resolve_versions(json_decode({:?}), json_decode({:?}), locked = json_decode({:?})))\n",
        roots.to_string(), packages.to_string(), locked.to_string(),
    )))
    .unwrap()
}

struct NativeRegistry {
    root: TempDir,
}

impl NativeRegistry {
    fn new(packages: &serde_json::Value) -> Self {
        let fixture = Self {
            root: TempDir::new().unwrap(),
        };
        let root = fixture.root.path();
        std::fs::create_dir_all(root.join(".cargo")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            root.join(".cargo/config.toml"),
            format!(
                "[source.crates-io]\nreplace-with = 'fixture'\n[source.fixture]\ndirectory = {:?}\n",
                root.join("vendor").to_str().unwrap()
            ),
        )
        .unwrap();
        for package in packages.as_array().unwrap() {
            let directory = root.join("vendor").join(format!(
                "{}-{}",
                package["name"].as_str().unwrap(),
                package["version"].as_str().unwrap()
            ));
            std::fs::create_dir_all(directory.join("src")).unwrap();
            std::fs::write(directory.join("src/lib.rs"), "").unwrap();
            std::fs::write(directory.join("build.rs"), "fn main() {}\n").unwrap();
            let mut manifest = format!(
                "[package]\nname = {}\nversion = {}\nedition = '2021'\n",
                package["name"], package["version"]
            );
            if let Some(links) = package.get("links") {
                writeln!(manifest, "links = {links}").unwrap();
            }
            if let Some(rust_version) = package.get("rust_version") {
                writeln!(manifest, "rust-version = {rust_version}").unwrap();
            }
            manifest += &Self::dependencies(
                package
                    .get("dependencies")
                    .unwrap_or(&serde_json::json!([])),
            );
            if let Some(features) = package.get("features") {
                write!(
                    manifest,
                    "\n[features]\n{}",
                    toml::to_string(features).unwrap()
                )
                .unwrap();
            }
            std::fs::write(directory.join("Cargo.toml"), manifest).unwrap();
            std::fs::write(
                directory.join(".cargo-checksum.json"),
                format!(r#"{{"files":{{}},"package":"{}"}}"#, "a".repeat(64)),
            )
            .unwrap();
        }
        fixture
    }

    fn dependencies(deps: &serde_json::Value) -> String {
        let mut manifest = "\n[dependencies]\n".to_string();
        for (i, dep) in deps.as_array().unwrap().iter().enumerate() {
            let alias = dep["alias"].as_str().map_or_else(
                || {
                    if deps
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|other| other["name"] == dep["name"])
                        .count()
                        > 1
                    {
                        format!("dep{i}")
                    } else {
                        dep["name"].as_str().unwrap().to_owned()
                    }
                },
                str::to_owned,
            );
            let mut attributes = format!("package = {}, version = {}", dep["name"], dep["req"]);
            for field in ["optional", "features", "default_features"] {
                if let Some(value) = dep.get(field) {
                    write!(attributes, ", {} = {value}", field.replace('_', "-")).unwrap();
                }
            }
            writeln!(manifest, "{alias} = {{ {attributes} }}").unwrap();
        }
        manifest
    }

    fn resolve(&self, roots: &serde_json::Value) -> Result<toml::Value, String> {
        self.metadata(roots)?;
        Ok(
            toml::from_str(&std::fs::read_to_string(self.root.path().join("Cargo.lock")).unwrap())
                .unwrap(),
        )
    }

    fn metadata(&self, roots: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.metadata_with_manifest(
            &("[workspace]\nresolver = '2'\n[package]\nname = 'fixture-root'\nversion = '0.1.0'\nedition = '2021'\n".to_string()
                + &Self::dependencies(roots)),
        )
    }

    fn metadata_with_manifest(&self, manifest: &str) -> Result<serde_json::Value, String> {
        std::fs::write(self.root.path().join("Cargo.toml"), manifest).unwrap();
        let output = Command::new("cargo")
            .args(["metadata", "--offline", "--format-version", "1"])
            .current_dir(self.root.path())
            .env("CARGO_HOME", self.root.path().join("cargo-home"))
            .output()
            .unwrap();
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(serde_json::from_slice(&output.stdout).unwrap())
    }
}

#[test]
fn cargo_solver_feature_convergence_matches_native_cargo_and_backtracks() {
    use serde_json::json;

    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let common = |features: &[&str]| json!({"name": "common", "req": "1", "source": source, "features": features, "default_features": false});
    let packages = json!([
        {"name": "left", "version": "1.0.0", "source": source, "dependencies": [common(&["weak"])]},
        {"name": "right", "version": "1.0.0", "source": source, "dependencies": [common(&["enable"])]},
        {"name": "default-user", "version": "1.0.0", "source": source, "dependencies": [{"name": "common", "req": "=1.2.0", "source": source}]},
        {"name": "common", "version": "1.9.0", "source": source, "features": {"weak": ["dep:stale"]},
            "dependencies": [{"name": "stale", "req": "1", "source": source, "optional": true}]},
        {"name": "common", "version": "1.2.0", "source": source,
            "features": {"weak": ["codec?/fast"], "enable": ["dep:codec"], "default": ["enable"]},
            "dependencies": [{"name": "implementation", "alias": "codec", "req": "1", "source": source, "optional": true, "features": ["base"], "default_features": false}, {"name": "always", "req": "1", "source": source}]},
        {"name": "implementation", "version": "1.0.0", "source": source, "features": {"base": [], "fast": []}},
        {"name": "stale", "version": "1.0.0", "source": source},
        {"name": "always", "version": "1.0.0", "source": source},
        {"name": "always", "version": "1.1.0", "source": source}
    ]);
    let native = NativeRegistry::new(&packages);
    let root = |name| json!({"name": name, "req": "1", "source": source});
    for roots in [
        json!([root("right"), root("left")]),
        json!([root("left"), root("right")]),
        json!([root("left")]),
        json!([common(&["weak", "enable"])]),
        json!([root("default-user"), root("left")]),
        json!([root("left"), root("default-user")]),
    ] {
        let _ = std::fs::remove_file(native.root.path().join("Cargo.lock"));
        let metadata = native.metadata(&roots).unwrap();
        let mut expected = metadata["resolve"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|node| {
                let package = metadata["packages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["id"] == node["id"])
                    .unwrap();
                (package["source"] != serde_json::Value::Null).then(|| {
                    let mut dependencies = node["dependencies"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|id| {
                            let dependency = metadata["packages"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|p| p["id"] == *id)
                                .unwrap();
                            json!([
                                dependency["name"],
                                dependency["version"],
                                dependency["source"]
                            ])
                        })
                        .collect::<Vec<_>>();
                    dependencies.sort_by_key(serde_json::Value::to_string);
                    (
                        package["name"].clone(),
                        package["version"].clone(),
                        node["features"].clone(),
                        json!(dependencies),
                    )
                })
            })
            .collect::<Vec<_>>();
        expected.sort_by_key(|(name, version, _, _)| (name.to_string(), version.to_string()));
        let answer: serde_json::Value = serde_json::from_str(&solve(&format!(
            "result = _json_encode(_cargo_resolve_versions(json_decode({:?}), json_decode({:?}), activate_features = True))\n", roots.to_string(), packages.to_string()
        ))).unwrap();
        assert_eq!(answer["status"], "resolved", "{roots}: {answer}");
        let actual = answer["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["name"].clone(),
                    p["version"].clone(),
                    p["features"].clone(),
                    p["dependencies"].clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{roots}");
    }
}

#[test]
fn cargo_solver_matches_native_cargo_version_requirements_offline() {
    use serde_json::json;

    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let packages = json!([
        "0.0.1",
        "0.0.2",
        "0.1.0",
        "0.1.9",
        "0.2.0",
        "1.0.0",
        "1.2.0",
        "1.2.0+2",
        "1.2.0+10",
        "1.2.3-alpha",
        "1.2.9",
        "1.3.0-alpha.2",
        "1.3.0-alpha.10",
        "1.3.0-beta",
        "1.3.0",
        "1.9.0",
        "2.0.0"
    ])
    .as_array()
    .unwrap()
    .iter()
    .map(|version| json!({"name": "dep", "version": version, "source": source}))
    .collect::<Vec<_>>();
    let packages = json!(packages);
    let native = NativeRegistry::new(&packages);
    let requirements = [
        "*",
        "1",
        "1.2",
        "^0",
        "^0.0",
        "^0.0.1",
        "^0.1.0",
        "~1",
        "~1.2",
        "~1.2.1",
        "1.*",
        "1.x",
        "1.2.*",
        "=1",
        "=1.2",
        ">1",
        ">=1.2",
        "<1.2",
        "<=1.2",
        ">1.2",
        ">=1, <1.3",
        "=1.2.0+ignored",
        ">=1.3.0-alpha.2, <1.3.0",
        "=1.3.0-alpha.10",
        "^1.3.0-alpha.2",
        "=3.0.0",
        "~1, >=1.2.3-alpha, <1.2.3",
        "~1.2, >=1.2.3-alpha, <1.2.3",
    ];
    for requirement in requirements {
        let _ = std::fs::remove_file(native.root.path().join("Cargo.lock"));
        let roots = json!([{"name": "dep", "req": requirement, "source": source}]);
        let answer = solve_snapshot(&roots, &packages, &json!([]));
        match native.resolve(&roots) {
            Ok(lock) => {
                let package = lock["package"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["name"].as_str() == Some("dep"))
                    .unwrap();
                assert_eq!(answer["status"], "resolved", "{requirement}: {answer}");
                assert_eq!(
                    answer["packages"][0]["version"].as_str(),
                    package["version"].as_str(),
                    "{requirement}: {answer}"
                );
            }
            Err(error) => {
                assert!(
                    error.contains("failed to select a version")
                        || error.contains("no matching package"),
                    "{requirement}: {error}"
                );
                assert_eq!(answer["status"], "conflict", "{requirement}: {answer}");
            }
        }
    }
}

#[test]
fn cargo_solver_matches_native_cargo_graph_constraints_and_lock_preference() {
    use serde_json::json;

    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let dep = |name: &str, req: &str| json!({"name": name, "req": req, "source": source});
    let packages = json!([
        {"name": "left", "version": "1.0.0", "source": source, "dependencies": [dep("common", "1")]},
        {"name": "right", "version": "1.0.0", "source": source, "dependencies": [dep("common", "=1.2.0")]},
        {"name": "wild", "version": "1.0.0", "source": source, "dependencies": [dep("common", "*")]},
        {"name": "common", "version": "1.2.0", "source": source},
        {"name": "common", "version": "1.9.0", "source": source},
        {"name": "common", "version": "2.0.0", "source": source},
        {"name": "ffi", "version": "1.0.0", "source": source, "links": "native"},
        {"name": "ffi", "version": "2.0.0", "source": source, "links": "native"},
    ]);
    let native = NativeRegistry::new(&packages);
    for roots in [
        json!([dep("left", "1"), dep("right", "1")]),
        json!([dep("common", "=1.2.0"), dep("common", "2")]),
        json!([dep("wild", "1"), dep("right", "1")]),
        json!([dep("common", "=1.2.0"), dep("common", "=1.9.0")]),
        json!([dep("ffi", "1"), dep("ffi", "2")]),
    ] {
        let _ = std::fs::remove_file(native.root.path().join("Cargo.lock"));
        let answer = solve_snapshot(&roots, &packages, &json!([]));
        match native.resolve(&roots) {
            Ok(lock) => {
                let mut expected = lock["package"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| p.get("source").is_some())
                    .map(|p| {
                        format!(
                            "{}@{}",
                            p["name"].as_str().unwrap(),
                            p["version"].as_str().unwrap()
                        )
                    })
                    .collect::<Vec<_>>();
                expected.sort();
                assert_eq!(answer["status"], "resolved", "{roots}: {answer}");
                let actual = answer["packages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| {
                        format!(
                            "{}@{}",
                            p["name"].as_str().unwrap(),
                            p["version"].as_str().unwrap()
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected, "{roots}");
            }
            Err(error) => {
                assert!(
                    error.contains("failed to select a version"),
                    "{roots}: {error}"
                );
                assert_eq!(answer["status"], "conflict", "{roots}: {answer}");
            }
        }
    }
    let _ = std::fs::remove_file(native.root.path().join("Cargo.lock"));
    native.resolve(&json!([dep("common", "=1.2.0")])).unwrap();
    let roots = json!([dep("common", "1")]);
    let lock = native.resolve(&roots).unwrap();
    let answer = solve_snapshot(
        &roots,
        &packages,
        &json!([{"name": "common", "version": "1.2.0", "source": source}]),
    );
    let common = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some("common"))
        .unwrap();
    assert_eq!(common["version"].as_str(), Some("1.2.0"));
    assert_eq!(answer["packages"][0]["version"], "1.2.0");
}

#[test]
fn cargo_solver_does_not_prefer_an_active_version_over_a_lock_or_newest_release() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
packages = [{"name": "dep", "version": v, "source": source} for v in ["1.0.0", "2.0.0"]]
roots = [{"name": "dep", "req": r, "source": source} for r in ["*", "=1.0.0"]]
answers = [_cargo_resolve_versions(roots, packages, locked = pins) for pins in [[], [packages[1]]]]
result = repr([[p["version"] for p in a["packages"]] for a in answers])
"#,
    );
    assert_eq!(result, r#"[["1.0.0", "2.0.0"], ["1.0.0", "2.0.0"]]"#);
}

#[test]
fn cargo_solver_bounds_metadata_and_search_work_for_wide_and_deep_graphs() {
    let result = solve(
        r#"
source = "registry+https://example.com/index"
roots = [{"name": "p" + str(i), "req": "1", "source": source} for i in range(60)]
wide = [{"name": r["name"], "version": v, "source": source} for r in roots for v in ["1.0.0", "1.1.0"]]
deep = [{"name": "p" + str(i), "version": "1.0.0", "source": source, "dependencies": [roots[i + 1]] if i + 1 < len(roots) else []} for i in range(len(roots))]
answers = [_cargo_resolve_versions(rs, ps, max_work = budget) for rs, ps in [(roots, wide), ([roots[0]], deep)] for budget in [100, 100000]]
result = repr([(a["status"], len(a.get("packages", []))) for a in answers])
"#,
    );
    assert_eq!(
        result,
        r#"[("limit", 0), ("resolved", 60), ("limit", 0), ("resolved", 60)]"#
    );
}

#[test]
fn cargo_solver_limits_oversized_links_before_selection() {
    let result = solve(
        r#"
roots = [{"name": "a", "source": "registry+fixture"}]
package = {"name": "a", "version": "1.0.0", "source": "registry+fixture", "links": "x" * 1001}
answer = _cargo_resolve_versions(roots, [package], max_work = 1000)
result = repr(answer["status"])
"#,
    );
    assert_eq!(result, r#""limit""#);
}

#[test]
fn cargo_solver_matches_native_semver_at_both_sides_of_requirement_boundaries() {
    use serde_json::json;

    let versions = [
        "0.0.0",
        "0.0.1",
        "0.0.2",
        "0.1.0",
        "0.1.9",
        "0.2.0",
        "1.0.0",
        "1.2.0",
        "1.2.1",
        "1.2.3-alpha",
        "1.2.3-alpha.2",
        "1.2.3-alpha.10",
        "1.2.3-beta",
        "1.2.3",
        "1.2.3+2",
        "1.2.9",
        "1.3.0-alpha",
        "1.3.0",
        "2.0.0",
        "18446744073709551615.0.0",
    ];
    let requirements = [
        "*",
        "x",
        "1",
        "1.2",
        "^0",
        "^0.0",
        "^0.0.1",
        "^0.1",
        "^0.1.1",
        "~1",
        "~1.2",
        "~1.2.1",
        "1.*",
        "1.X",
        "1.*.*",
        ">1.*",
        "1.2.x",
        "=1",
        "=1.2",
        "=1.2.3+ignored",
        ">1",
        ">=1.2",
        "<1.2",
        "<=1.2",
        ">1.2",
        ">=1.2.1, <1.3",
        "^1.2.3-alpha",
        ">=1.2.3-alpha.2, <1.2.3",
        "~1, >=1.2.3-alpha",
        "~1.2, >=1.2.3-alpha",
        "~1.2.0, >=1.2.3-alpha",
        ">=1.2.3-alpha, <1.3.0",
        "18446744073709551615",
    ];
    let cases = versions
        .iter()
        .flat_map(|version| {
            requirements.iter().map(move |requirement| {
                let matches = semver::VersionReq::parse(requirement)
                    .unwrap()
                    .matches(&semver::Version::parse(version).unwrap());
                (version, requirement, matches)
            })
        })
        .collect::<Vec<_>>();
    let input = json!(cases
        .iter()
        .map(|(version, req, _)| json!([version, req]))
        .collect::<Vec<_>>());
    let actual: Vec<bool> = serde_json::from_str(&solve(&format!(
        "cases = json_decode({:?})\nresult = _json_encode([_cargo_resolve_versions([{{\"name\": \"dep\", \"source\": \"fixture\", \"req\": req}}], [{{\"name\": \"dep\", \"version\": v, \"source\": \"fixture\"}}])[\"status\"] == \"resolved\" for v, req in cases])\n",
        input.to_string()
    ))).unwrap();
    for ((version, req, expected), actual) in cases.iter().zip(actual) {
        assert_eq!(actual, *expected, "{req} against {version}");
    }
}

#[test]
fn cargo_solver_refuses_to_silently_ignore_unactivated_dependency_options() {
    use serde_json::json;

    for (field, value) in [
        ("features", json!(["enabled"])),
        ("optional", json!(true)),
        ("target", json!("cfg(unix)")),
        ("kind", json!("build")),
        ("default_features", json!(false)),
        ("default-features", json!(false)),
    ] {
        let mut request = json!({"name": "dep", "source": "fixture", "req": "1"});
        request[field] = value;
        let error = eval_prelude_source_to_repr(format!(
            "{}\n{}\n{}\n{}\n{}\nresult = repr(_cargo_resolve_versions([json_decode({:?})], []))\n",
            include_str!("../../prelude/common.star"),
            include_str!("../../prelude/cargo_versions.star"),
            include_str!("../../prelude/cargo_lock_policy.star"),
            include_str!("../../prelude/cargo_solver.star"),
            include_str!("../../prelude/cargo_features.star"),
            request.to_string(),
        ))
        .unwrap_err();
        assert!(
            error.contains(&format!("normalize `{field}`")),
            "{field}: {error}"
        );
    }
}
