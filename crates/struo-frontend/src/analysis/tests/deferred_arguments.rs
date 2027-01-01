use std::sync::Arc;

use super::*;
use crate::deferred_graph::{DeferredArgs, DeferredExpansion, DeferredGraph};

const SOURCE: &str = r#"
TEMPLATE = {"items": [1], "nested": {"pair": ("a", 1)}}

def _impl(ctx):
    return {}

def first(ctx):
    template = defer_graph(key = "template", after = [], implementation = "second", promises = {"template": "custom"}, args = TEMPLATE)
    template["args"]["items"].append(2)
    template["args"]["nested"]["pair"].append(3)
    template["args"]["nested"]["added"] = True
    if TEMPLATE != {"items": [1], "nested": {"pair": ("a", 1)}}:
        fail("request mutation changed the module template")
    state = {"pair": ("a", 1), "items": [1], "seed": ctx["args"]["seed"], "input": ctx["extra"]}
    kept = defer_graph(key = "kept", after = [], implementation = "second", promises = {"kept": "custom"}, args = state)
    if type(kept["args"]) != "dict" or dict(kept["args"], extra = 1)["extra"] != 1:
        fail("defer_graph args must stay a real Starlark dict")
    state["items"].append(2)
    edited = defer_graph(key = "edited", after = [], implementation = "second", promises = {"edited": "custom"}, args = state)
    edited["args"]["added"] = 99
    if "items" not in edited["args"] or edited["args"].get("seed") != ctx["args"]["seed"]:
        fail("captured args dict inspection failed")
    edited["args"]["items"].append(3)
    edited["args"].update({"updated": True})
    edited["implementation"] = "third"
    replaced = defer_graph(key = "replaced", after = [], implementation = "second", promises = {"replaced": "custom"}, args = state)
    replaced["args"] = {"items": [1, 2], "ratio": 1.5}
    by_hand = {"key": "by_hand", "after": [], "implementation": "second", "promises": {"by_hand": "custom"}, "args": {"by": "hand"}}
    return {"targets": [{"name": "now", "kind": "custom"}], "deferred": [kept, edited, by_hand, replaced, template]}

custom = target_kind(impl = _impl)
"#;

fn requests() -> BTreeMap<String, DeferredGraph> {
    let pool = Arc::new(struo_foundation::ResourcePool::new(
        struo_foundation::ResourceLimits::new(1, 1024 * 1024 * 1024),
    ));
    crate::analysis::with_analysis_resources_blocking(pool, expand)
}

fn expand() -> BTreeMap<String, DeferredGraph> {
    let workspace = TempDir::new().unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"modules(
    paths = ["defs.star"],
)
"#,
    )
    .unwrap();
    std::fs::write(workspace.path().join("defs.star"), SOURCE).unwrap();
    let engine = AnalysisEngine::for_workspace(workspace.path()).unwrap();
    let mut target = target("custom");
    target.deferred = Some(Arc::new(DeferredExpansion {
        owner: target.label.clone(),
        request: DeferredGraph {
            key: "first".into(),
            after: Vec::new(),
            after_any: false,
            fallback: None,
            implementation: "workspace//defs.star:first".into(),
            promises: BTreeMap::from([("now".into(), "custom".into())]),
            build_deps: BTreeMap::new(),
            selectors: BTreeMap::new(),
            args: DeferredArgs::from(serde_json::json!({"seed": "kept"})),
            read: BTreeMap::new(),
            read_if_contains: BTreeMap::new(),
            follow_directory_links: false,
        },
    }));
    let targets = engine
        .expand_graph(
            workspace.path(),
            &target,
            &serde_json::json!({"extra": "from inputs"}),
        )
        .unwrap()
        .targets;
    assert!(targets
        .iter()
        .any(|target| target.label.name == "now" && target.deferred.is_none()));
    targets
        .into_iter()
        .filter_map(|target| Some((target.label.name, target.deferred?.request.clone())))
        .collect()
}

#[test]
fn a_request_carries_its_arguments_as_declared_or_as_changed_before_the_return() {
    let requests = requests();
    assert_eq!(
        requests["template"].args.to_value(),
        serde_json::json!({"items": [1, 2], "nested": {"pair": ["a", 1, 3], "added": true}})
    );
    assert_eq!(
        requests["kept"].args.to_value(),
        serde_json::json!({"pair": ["a", 1], "items": [1], "seed": "kept", "input": "from inputs"})
    );
    assert_eq!(
        requests["kept"].implementation,
        "workspace//defs.star:second"
    );
    assert_eq!(
        requests["by_hand"].implementation,
        "workspace//defs.star:second"
    );
    let edited = requests["edited"].args.to_value();
    assert_eq!(edited["items"], serde_json::json!([1, 2, 3]));
    assert_eq!(edited["added"], serde_json::json!(99));
    assert_eq!(edited["updated"], serde_json::json!(true));
    assert_eq!(edited["seed"], "kept");
    assert_eq!(
        requests["edited"].implementation,
        "workspace//defs.star:third"
    );
    let replaced = requests["replaced"].args.to_value();
    assert_eq!(replaced["items"], serde_json::json!([1, 2]));
    assert_eq!(replaced.as_object().unwrap().len(), 2);
    assert_eq!(
        requests["by_hand"].args.to_value(),
        serde_json::json!({"by": "hand"})
    );
}

#[test]
fn deferred_request_dict_supports_lazy_fast_path_and_full_dict_operations() {
    let source = r#"
TOP_LEVEL_TEMPLATE = defer_graph(key = "top", after = [], implementation = "second", promises = {"top": "custom"}, args = {"frozen": True})
def _impl(ctx): return {}
def first(ctx):
    state = {"items": [1, 2], "nested": {"k": "v"}}
    untouched = defer_graph(key = "untouched", after = [], implementation = "second", promises = {"untouched": "custom"}, args = state)
    state["items"].append(99)
    if type(untouched) != "dict" or "args" not in untouched or "missing" in untouched or len(untouched) != 9 or untouched.get("missing", "fallback") != "fallback":
        fail("basic dict protocol failed")
    if "args" not in untouched.keys():
        fail("args missing from keys()")
    copied = dict(untouched)
    if copied["args"] != {"items": [1, 2], "nested": {"k": "v"}} or copied != untouched or untouched != copied:
        fail("dict/eq failed")
    plain = {"extra": 1}
    plain.update(untouched)
    if plain["key"] != "untouched" or plain["extra"] != 1 or ({"extra": 1} | untouched)["key"] != "untouched" or not json_encode(untouched):
        fail("update/or/json_encode failed")
    merged = untouched | {"implementation": "merged"}
    if merged["implementation"] != "merged" or merged["args"] != copied["args"]:
        fail("bit_or merge failed")
    popped_req = defer_graph(key = "popped", after = [], implementation = "second", promises = {"popped": "custom"}, args = {"a": 1})
    if popped_req.pop("args") != {"a": 1} or "args" in popped_req:
        fail("pop(args) failed")
    popped_req.setdefault("args", {"b": 2})
    if popped_req["args"] != {"b": 2}:
        fail("setdefault(args) failed")
    updated = defer_graph(key = "updated", after = [], implementation = "second", promises = {"updated": "custom"}, args = {"a": 1})
    updated.update({"args": {"c": 3}}, implementation = "fourth")
    if updated != defer_graph(key = "updated", after = [], implementation = "fourth", promises = {"updated": "custom"}, args = {"c": 3}):
        fail("deferred request equality failed")
    cleared = defer_graph(key = "cleared", after = [], implementation = "second", promises = {"cleared": "custom"}, args = {"a": 1})
    cleared.clear()
    if len(cleared) != 0 or bool(cleared):
        fail("clear() failed")
    return {"targets": [{"name": "now", "kind": "custom"}], "deferred": [untouched, popped_req, updated]}
custom = target_kind(impl = _impl)
"#;
    let pool = Arc::new(struo_foundation::ResourcePool::new(
        struo_foundation::ResourceLimits::new(1, 1024 * 1024 * 1024),
    ));
    let requests: BTreeMap<String, DeferredGraph> =
        crate::analysis::with_analysis_resources_blocking(pool, || {
            let workspace = TempDir::new().unwrap();
            std::fs::write(
                workspace.path().join("struo.star"),
                r#"modules(
    paths = ["defs.star"],
)
"#,
            )
            .unwrap();
            std::fs::write(workspace.path().join("defs.star"), source).unwrap();
            let engine = AnalysisEngine::for_workspace(workspace.path()).unwrap();
            let mut target = target("custom");
            target.deferred = Some(Arc::new(DeferredExpansion {
                owner: target.label.clone(),
                request: DeferredGraph {
                    key: "first".into(),
                    after: Vec::new(),
                    after_any: false,
                    fallback: None,
                    implementation: "workspace//defs.star:first".into(),
                    promises: BTreeMap::from([("now".into(), "custom".into())]),
                    build_deps: BTreeMap::new(),
                    selectors: BTreeMap::new(),
                    args: DeferredArgs::from(serde_json::json!({})),
                    read: BTreeMap::new(),
                    read_if_contains: BTreeMap::new(),
                    follow_directory_links: false,
                },
            }));
            engine
                .expand_graph(workspace.path(), &target, &serde_json::json!({}))
                .unwrap()
                .targets
                .into_iter()
                .filter_map(|target| Some((target.label.name, target.deferred?.request.clone())))
                .collect()
        });
    assert_eq!(
        requests["untouched"].args.to_value(),
        serde_json::json!({"items": [1, 2], "nested": {"k": "v"}})
    );
    assert_eq!(
        requests["popped"].args.to_value(),
        serde_json::json!({"b": 2})
    );
    assert_eq!(
        requests["updated"].args.to_value(),
        serde_json::json!({"c": 3})
    );
    assert_eq!(
        requests["updated"].implementation,
        "workspace//defs.star:fourth"
    );
}
