use super::*;
use serde_json::json;

#[test]
fn cargo_graph_resolves_retained_pins_from_sparse_registry_history() {
    let fixture = r#"
def history(name):
    old = [{"name": "historical-" + str(i), "req": "^2.13"} for i in range(67)]
    rows = [_json_encode({"name": name, "vers": "1." + str(i) + ".0", "deps": [{"name": "leaf", "req": "1"}] if i == 37 else old, "cksum": "a" * 64}) for i in range(260)]
    rows.append(_json_encode({"name": name, "vers": "1.999.0", "deps": [{"name": "invalid", "req": "^oops"}], "cksum": "a" * 64}))
    text = "\n".join(rows)
    observed = _cargo_registry_candidates(_cargo_registry_packages(text, source, name, max_work = 2000000, compact = True))
    if len(observed) != 260 or any([p["version"] == "1.999.0" for p in observed]):
        fail("invalid historical index record was admitted")
    full = _cargo_registry_packages(text, source, name, max_work = 2000000)
    if any([_cargo_registry_unpack(observed[i]) != full[i] for i in [0, 37, 259]]):
        fail("compact history lost registry metadata")
    return observed

source = _CARGO_CRATES_IO_SOURCES[0]
names = ["driver-a", "driver-b", "driver-c", "driver-d"]
leaf = _cargo_registry_packages(_json_encode({"name": "leaf", "vers": "1.0.0", "deps": [], "cksum": "b" * 64}), source, "leaf")[0]
root = {"name": "root", "version": "1.0.0", "source": "path+root", "workspace_member": True, "dependencies": [{"name": name, "req": "1", "source": source} for name in names]}
packages = [root, leaf] + [p for name in names for p in history(name)]
locked = [{"name": name, "version": "1.37.0", "source": source, "dependencies": [["leaf", "1.0.0", source]]} for name in names] + [leaf]
args = {"roots": [root], "locked": locked, "resolver": "2", "host": {}, "target": {}, "rust_policy": None, "rustc_version": "1.99.0"}
def solve_history():
    answer = _cargo_graph_solve(args, packages)
    unpacked = _cargo_graph_solve(args, [_cargo_registry_unpack(p) for p in packages])
    if answer["selection"] != unpacked["selection"] or answer["units"] != unpacked["units"]:
        fail("compact history changed version selection or compilation contexts")
    return answer

answer = solve_history()
result = _json_encode([[p["name"], p["version"], [d[0] for d in p["dependencies"]]] for p in answer["selection"]["packages"]])
"#;
    let answer: serde_json::Value = serde_json::from_str(
        &eval_prelude_source_to_repr(format!("{}\n{fixture}", all_prelude_source())).unwrap(),
    )
    .unwrap();
    assert_eq!(
        answer,
        json!([
            ["driver-a", "1.37.0", ["leaf"]],
            ["driver-b", "1.37.0", ["leaf"]],
            ["driver-c", "1.37.0", ["leaf"]],
            ["driver-d", "1.37.0", ["leaf"]],
            ["leaf", "1.0.0", []],
            [
                "root",
                "1.0.0",
                ["driver-a", "driver-b", "driver-c", "driver-d"]
            ]
        ])
    );
}

#[test]
fn cargo_solver_retains_native_locks_until_a_manifest_change_unlocks_the_source() {
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let packages = json!([
        {"name": "common", "version": "1.9.0", "source": source},
        {"name": "common", "version": "1.2.0", "source": source, "features": {"compat": []}},
        {"name": "new-dependency", "version": "1.0.0", "source": source}
    ]);
    let native = NativeRegistry::new(&packages);
    let locked = json!([{"name": "common", "version": "1.9.0", "source": source}]);
    let request = json!({"name": "common", "req": "1", "source": source, "features": ["compat"]});
    for unlock in [false, true] {
        let _ = std::fs::remove_file(native.root.path().join("Cargo.lock"));
        native
            .resolve(&json!([{"name": "common", "req": "=1.9.0", "source": source}]))
            .unwrap();
        let mut roots = json!([request]);
        if unlock {
            roots.as_array_mut().unwrap().push(json!({
                "name": "new-dependency", "req": "1", "source": source
            }));
        }
        let native_result = native.metadata(&roots);
        assert_eq!(native_result.is_ok(), unlock, "{native_result:?}");
        let answer: serde_json::Value = serde_json::from_str(&solve(&format!(
            "result = _json_encode(_cargo_resolve_versions(json_decode({:?}), json_decode({:?}), locked = json_decode({:?}), activate_features = True))\n",
            roots.to_string(), packages.to_string(), locked.to_string()
        ))).unwrap();
        if unlock {
            assert_eq!(answer["status"], "resolved", "{answer}");
            assert_eq!(answer["packages"][0]["version"], "1.2.0");
        } else {
            assert_eq!(answer["status"], "conflict", "{answer}");
        }
    }
}

#[test]
fn cargo_solver_preserves_the_parents_locked_edge_before_global_fallback() {
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let left = json!({"name": "left", "req": "1", "source": source});
    let right = json!({"name": "right", "req": "1", "source": source});
    let packages = json!([
        {"name": "left", "version": "1.0.0", "source": source,
            "dependencies": [{"name": "common", "req": "*", "source": source}]},
        {"name": "right", "version": "1.0.0", "source": source,
            "dependencies": [{"name": "common", "req": "1", "source": source}]},
        {"name": "common", "version": "1.0.0", "source": source},
        {"name": "common", "version": "2.0.0", "source": source}
    ]);
    let native = NativeRegistry::new(&packages);
    let second = native.root.path().join("vendor/common-1.0.0");
    let held = native.root.path().join("held-common");
    std::fs::rename(&second, &held).unwrap();
    native.resolve(&json!([left])).unwrap();
    std::fs::rename(&held, &second).unwrap();
    let previous = native.resolve(&json!([left, right])).unwrap();
    let parent = previous["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some("left"))
        .unwrap();
    assert_eq!(parent["dependencies"][0].as_str(), Some("common 2.0.0"));
    let lock = native.resolve(&json!([left])).unwrap();
    let common = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some("common"))
        .unwrap();
    assert_eq!(common["version"].as_str(), Some("2.0.0"));
    let locked = json!([
        {"name": "left", "version": "1.0.0", "source": source, "dependencies": [["common", "2.0.0", source]]},
        {"name": "right", "version": "1.0.0", "source": source, "dependencies": [["common", "1.0.0", source]]},
        {"name": "common", "version": "1.0.0", "source": source},
        {"name": "common", "version": "2.0.0", "source": source}
    ]);
    let answer = solve_snapshot(&json!([left]), &packages, &locked);
    assert_eq!(answer["status"], "resolved", "{answer}");
    assert_eq!(answer["packages"][0]["version"], "2.0.0");
}

#[test]
fn cargo_solver_unlocks_transitive_sources_without_losing_unrelated_pins() {
    let answer = solve(
        r#"
a, b, c, d = ["registry+" + name for name in ["a", "b", "c", "d"]]
packages = [
    {"name": "new", "version": "1.0.0", "source": a},
    {"name": "common", "version": "1.9.0", "source": c},
    {"name": "common", "version": "1.2.0", "source": c, "features": {"compat": []}},
    {"name": "unrelated", "version": "1.0.0", "source": d},
    {"name": "unrelated", "version": "1.1.0", "source": d},
]
locked = [
    {"id": "old", "name": "old", "version": "1.0.0", "source": a, "dependencies": ["left", "right"]},
    {"id": "left", "name": "left", "version": "1.0.0", "source": b, "dependencies": ["common"]},
    {"id": "right", "name": "right", "version": "1.0.0", "source": b, "dependencies": ["common"]},
    {"id": "common", "name": "common", "version": "1.9.0", "source": c},
    {"id": "unrelated", "name": "unrelated", "version": "1.0.0", "source": d},
]
roots = [{"name": "common", "req": "1", "source": c, "features": ["compat"]}, {"name": "unrelated", "source": d}]
before = repr((packages, locked))
rejected = _cargo_resolve_versions(roots, packages, locked = locked, activate_features = True)
roots.append({"name": "new", "source": a})
accepted = _cargo_resolve_versions(roots, packages, locked = locked, activate_features = True)
reordered = _cargo_resolve_versions(list(reversed(roots)), list(reversed(packages)), locked = list(reversed(locked)), activate_features = True)
result = repr((rejected["status"], accepted["status"], [(p["name"], p["version"]) for p in accepted["packages"]], accepted["packages"] == reordered["packages"], before == repr((packages, locked))))
"#,
    );
    assert_eq!(
        answer,
        r#"("conflict", "resolved", [("common", "1.2.0"), ("new", "1.0.0"), ("unrelated", "1.0.0")], True, True)"#
    );
}

#[test]
fn cargo_solver_canonicalizes_multi_version_locked_parent_edges() {
    let result = solve(
        r#"
s = "registry+fixture"
packages = [
    {"name": "parent", "version": "1.0.0", "source": s, "dependencies": [{"name": "common", "alias": "broad", "source": s}, {"name": "common", "alias": "narrow", "req": "2", "source": s}]},
    {"name": "common", "version": "1.0.0", "source": s},
    {"name": "common", "version": "2.0.0", "source": s},
]
edges = [["common", "1.0.0", s], ["common", "2.0.0", s]]
locks = [[dict(packages[0], dependencies = deps)] + packages[1:] for deps in [edges, list(reversed(edges))]]
answers = [_cargo_resolve_versions([{"name": "parent", "source": s}], packages, locked = previous) for previous in locks]
result = repr((answers[0] == answers[1], [p["version"] for p in answers[0]["packages"] if p["name"] == "common"]))
"#,
    );
    assert_eq!(result, r#"(True, ["1.0.0", "2.0.0"])"#);
}

#[test]
fn cargo_solver_charges_repeated_long_prerelease_lock_matching() {
    let result = solve(
        r#"
locked = [{"name": "p", "version": "1.0.0-" + ".".join(["a"] * 2000), "source": "r"}]
roots = [{"name": "p", "req": "^1.0.0-a", "source": "r"} for _ in range(100)]
answer = _cargo_resolve_versions(roots, [], locked = locked, max_work = 10000)
result = repr(answer["status"])
"#,
    );
    assert_eq!(result, r#""limit""#);
}

#[test]
fn cargo_solver_walks_mutable_path_manifests_without_unlocking_on_local_version_changes() {
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    let packages = json!([
        {"name": "common", "version": "1.9.0", "source": source},
        {"name": "common", "version": "1.2.0", "source": source, "features": {"compat": []}},
        {"name": "added", "version": "1.0.0", "source": source}
    ]);
    for changed_dependency in [false, true] {
        let native = NativeRegistry::new(&packages);
        std::fs::create_dir_all(native.root.path().join("local/src")).unwrap();
        std::fs::write(native.root.path().join("local/src/lib.rs"), "").unwrap();
        std::fs::write(native.root.path().join("Cargo.toml"),
            "[workspace]\nresolver='2'\n[package]\nname='fixture-root'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nlocal={path='local'}\n").unwrap();
        std::fs::write(native.root.path().join("local/Cargo.toml"),
            "[package]\nname='local'\nversion='1.0.0'\nedition='2021'\n[dependencies]\ncommon='1'\n").unwrap();
        let metadata = || {
            Command::new("cargo")
                .args(["metadata", "--offline", "--format-version", "1"])
                .current_dir(native.root.path())
                .env("CARGO_HOME", native.root.path().join("home"))
                .output()
                .unwrap()
        };
        assert!(metadata().status.success());
        let previous = std::fs::read_to_string(native.root.path().join("Cargo.lock")).unwrap();
        std::fs::write(native.root.path().join("Cargo.toml"),
            "[workspace]\nresolver='2'\n[package]\nname='fixture-root'\nversion='0.2.0'\nedition='2021'\n[dependencies]\nlocal={path='local'}\n").unwrap();
        std::fs::write(native.root.path().join("local/Cargo.toml"), format!(
            "[package]\nname='local'\nversion='2.0.0'\nedition='2021'\n[dependencies]\ncommon={{version='1',features=['compat']}}\n{}",
            if changed_dependency { "added='1'\n" } else { "" }
        )).unwrap();
        let output = metadata();
        assert_eq!(
            output.status.success(),
            changed_dependency,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let answer = eval_prelude_source_to_repr(format!(r#"
{prelude}
s = {source:?}
root = {{"name": "fixture-root", "version": "0.2.0", "source": "path+root", "workspace_member": True, "dependencies": [{{"name": "local", "req": "2", "source": "path+local"}}]}}
local = {{"name": "local", "version": "2.0.0", "source": "path+local", "workspace_member": True, "dependencies": [{{"name": "common", "req": "1", "source": s, "features": ["compat"]}}] + ([{{"name": "added", "req": "1", "source": s}}] if {changed} else [])}}
locked = _cargo_lock_packages(toml_decode({previous:?}))
result = repr(_cargo_resolve_versions([{{"name": "fixture-root", "req": "=0.2.0", "source": "path+root"}}], json_decode({packages:?}) + [root, local], locked = locked, local_packages = [root, local], activate_features = True)["status"])
"#, prelude=all_prelude_source(), packages=packages.to_string(), changed=if changed_dependency { "True" } else { "False" })).unwrap();
        assert_eq!(
            answer,
            if changed_dependency {
                "\"resolved\""
            } else {
                "\"conflict\""
            }
        );
    }
}
