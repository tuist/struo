use super::*;
use serde_json::json;

const FIXTURE: &str = r#"
source = "registry+https://github.com/rust-lang/crates.io-index"
platform = {"triple": "x86_64-unknown-linux-gnu", "cfg": {"unix": [], "target_os": ["linux"]}}

def _edge(name, req, **fields):
    return dict({"name": name, "rename": None, "source": source, "req": req, "kind": None, "target": None, "optional": False, "uses_default_features": True, "features": []}, **fields)

def _registry(name, version, features = {}, dependencies = []):
    return {"name": name, "version": version, "source": source, "features": features, "dependencies": dependencies}

def _pin(name, version, dependencies = [], local = False):
    return {"id": name + "-" + version, "name": name, "version": version, "source": "" if local else source, "checksum": None, "dependencies": dependencies}

app = {"name": "app", "version": "1.0.0", "source": "path+app", "workspace_member": True, "features": {}, "dependencies": [
    _edge("used", "^1", features = ["extra"]),
    _edge("skipped", "^1", optional = True),
    _edge("win", "^1", target = "cfg(windows)"),
    _edge("used", "^0.9", rename = "used_old"),
]}
tool = {"name": "tool", "version": "1.0.0", "source": "path+tool", "workspace_member": True, "features": {}, "dependencies": [_edge("toolonly", "^1")]}
used = _registry("used", "1.2.0", features = {"extra": ["dep:gated"]}, dependencies = [
    _edge("gated", "^1", optional = True),
    _edge("unreached", "^1", optional = True),
    _edge("devonly", "^1", kind = "dev"),
])
others = [_registry("used", "0.9.0")] + [_registry(name, "1.0.0") for name in ["gated", "skipped", "win", "unreached", "devonly", "toolonly"]]
packages = [app, tool, used] + others
roots = [{"name": "app", "source": "path+app"}, {"name": "tool", "source": "path+tool"}]
consumers = [{"identity": ["app", "1.0.0", "path+app"], "name": "app"}, {"identity": ["tool", "1.0.0", "path+tool"], "name": "tool"}]

def _locked(app_dependencies):
    return [
        _pin("app", "1.0.0", app_dependencies, local = True),
        _pin("tool", "1.0.0", ["toolonly-1.0.0"], local = True),
        _pin("used", "1.2.0", ["gated-1.0.0", "unreached-1.0.0"]),
        _pin("used", "0.9.0"),
    ] + [_pin(name, "1.0.0") for name in ["gated", "skipped", "win", "unreached", "toolonly"]]

def _names(units):
    return sorted([unit["package"][0] + "@" + unit["package"][1] for unit in units])

complete = _locked(["used-1.2.0", "used-0.9.0", "skipped-1.0.0", "win-1.0.0"])
solved = _cargo_resolve_manifest_graph(packages, roots, resolver = "2", host = platform, target = platform, dev_units = True)
followed = _cargo_locked_units(packages, complete, roots, "2", platform, platform)
stale = _cargo_locked_units(packages, _locked(["used-0.9.0", "skipped-1.0.0", "win-1.0.0"]), roots, "2", platform, platform)
disagreeing = _cargo_locked_units([app, tool, dict(used, features = {})] + others, complete, roots, "2", platform, platform)
exhausted = _cargo_locked_units(packages, complete, roots, "2", platform, platform, max_work = 20)
registry_ids = [(package["name"], package["version"], package["source"]) for package in packages if not package["source"].startswith("path+")]
records = {identity: {"name": identity[0], "version": identity[1], "source": identity[2], "checksum": "c"} for identity in registry_ids}
sources = {}
set_targets = []
composed = _cargo_locked_compose({"label": {"name": "w"}}, followed, consumers, records, {source: {"dl": "https://example.invalid/{crate}/{version}/download"}}, {identity: "c" for identity in registry_ids}, sources, {}, set_targets)
package_of = {sources[identity]["name"]: identity for identity in sources}
set_deps = {target["name"]: target["deps"] for target in set_targets}

def _flatten(refs):
    found = {}
    pending = list(refs)
    for _ in range(10000):
        if not pending:
            break
        name = pending.pop().removeprefix("./")
        if name in package_of:
            found[package_of[name]] = True
        else:
            pending.extend(set_deps[name])
    return sorted(found)

reach = {name: _flatten(refs) for name, refs in composed.items()}
result = _json_encode({
    "solved": solved["status"],
    "same": solved["units"] == followed,
    "followed": _names(followed),
    "stale": _names(stale),
    "disagreeing": disagreeing,
    "exhausted": exhausted,
    "reach": {name: [package[0] + "@" + package[1] for package in reached] for name, reached in reach.items()},
})
"#;

#[test]
fn cargo_locked_units_follow_the_lockfile_as_selection_does() {
    let answer: serde_json::Value = serde_json::from_str(
        &eval_prelude_source_to_repr(format!("{}\n{FIXTURE}", all_prelude_source())).unwrap(),
    )
    .unwrap();
    assert_eq!(answer["solved"], "resolved");
    assert_eq!(answer["same"], true);
    assert_eq!(
        answer["followed"],
        json!([
            "app@1.0.0",
            "gated@1.0.0",
            "tool@1.0.0",
            "toolonly@1.0.0",
            "used@0.9.0",
            "used@1.2.0"
        ])
    );
    assert_eq!(
        answer["stale"],
        json!(["app@1.0.0", "tool@1.0.0", "toolonly@1.0.0", "used@0.9.0"])
    );
    assert_eq!(answer["disagreeing"], json!(null));
    assert_eq!(answer["exhausted"], json!(null));
    assert_eq!(
        answer["reach"],
        json!({
            "app": ["gated@1.0.0", "used@0.9.0", "used@1.2.0"],
            "tool": ["toolonly@1.0.0"],
        })
    );
}

#[test]
fn cargo_registry_discovery_bound_grows_with_the_lockfile() {
    let round = |locked: usize| {
        eval_prelude_source_to_repr(format!(
            r#"{}
source = "registry+https://github.com/rust-lang/crates.io-index"
platform = {{"triple": "aarch64-apple-darwin", "cfg": {{"unix": [], "target_os": ["macos"]}}}}
app = {{"name": "app", "version": "1.0.0", "source": "path+app", "workspace_member": True, "features": {{}}, "dependencies": [
    {{"name": "gui", "rename": None, "source": source, "req": "^1", "kind": None, "target": None, "optional": False, "uses_default_features": True, "features": []}},
]}}
args = {{
    "ctx": {{"label": {{"name": "w"}}, "attr": {{}}, "files": {{}}}},
    "packages": [app],
    "roots": [{{"name": "app", "source": "path+app"}}],
    "resolver": "2",
    "host": platform,
    "target": platform,
    "rust_policy": None,
    "rustc_version": "1.100.1",
    "locked": [{{"name": "crate" + str(index), "version": "1.0.0", "source": source, "checksum": None, "dependencies": []}} for index in range({locked})],
    "seen": {{_json_encode([source, "crate" + str(index)]): True for index in range(4096)}},
    "registries": {{}},
    "registry_packages": [],
    "round": 1,
    "promises": {{}},
    "consumers": [],
}}
result = repr(sorted([target["attrs"]["url"] for target in _cargo_graph_round(args)["targets"]]))
"#,
            all_prelude_source()
        ))
    };
    // Discovery has already observed 4096 indexes when the selection asks
    // for one more: only a lockfile that large may take it past the base bound.
    assert_eq!(
        round(5000).unwrap(),
        r#"["https://index.crates.io/3/g/gui", "https://index.crates.io/config.json"]"#
    );
    let unlocked = round(0).unwrap_err();
    assert!(
        unlocked.contains("Cargo registry discovery exceeds 4096 metadata observations"),
        "{unlocked}"
    );
}
