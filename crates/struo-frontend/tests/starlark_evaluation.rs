use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::{json, Value as Json};
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::globals_for_prelude;

fn run(source: &str) -> Result<Json, String> {
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("test.star", source.to_owned(), &Dialect::Standard)
            .map_err(|error| error.to_string())?;
        Evaluator::new(&module)
            .eval_module(ast, &globals_for_prelude())
            .map_err(|error| error.to_string())?;
        module
            .get("result")
            .unwrap()
            .to_json_value()
            .map_err(|error| error.to_string())
    })
}

#[allow(clippy::needless_pass_by_value)]
fn call(source: &str, modules: BTreeMap<String, String>) -> String {
    format!(
        "result = evaluate_starlark({}, bindings = {{}}, exports = [\"value\"], modules = {})",
        serde_json::to_string(source).unwrap(),
        serde_json::to_string(&modules).unwrap(),
    )
}

#[allow(clippy::needless_pass_by_value)]
fn aliased_call(source: &str, modules: BTreeMap<String, String>, aliases: Json) -> String {
    call(source, modules).replace(
        "bindings =",
        &format!("load_aliases = {aliases}, bindings ="),
    )
}

#[test]
fn source_local_aliases_route_identical_literals_without_rewriting_inspection() {
    let modules = BTreeMap::from([
        (
            "left".to_owned(),
            "load(':defs', 'item')\nvalue = item.name".to_owned(),
        ),
        (
            "right".to_owned(),
            "load(':defs', 'item')\nvalue = item.name".to_owned(),
        ),
        (
            "opaque ../left:defs".to_owned(),
            "item = opaque_record({'name': 'left'})".to_owned(),
        ),
        (
            "opaque //right:defs".to_owned(),
            "item = opaque_record({'name': 'right'})".to_owned(),
        ),
        (
            ":defs".to_owned(),
            "item = opaque_record({'name': 'global-decoy'})".to_owned(),
        ),
    ]);
    let aliases = json!({"left": {":defs": "opaque ../left:defs"}, "right": {":defs": "opaque //right:defs"}});
    let source =
        "load('left', left = 'value')\nload('right', right = 'value')\nvalue = [left, right]";
    assert_eq!(
        run(&aliased_call(source, modules, aliases)).unwrap(),
        json!({"value": ["left", "right"]})
    );
    assert_eq!(run("result = starlark_loads(\"load(':defs', 'a')\\nload('other', 'b')\\nload(':defs', 'c')\")").unwrap(), json!([":defs", "other", ":defs"]));
}

#[test]
fn aliases_preserve_canonical_module_identity_freezing_and_error_provenance() {
    let modules = BTreeMap::from([(
        "canonical".to_owned(),
        "item = opaque_record({'items': [3]})".to_owned(),
    )]);
    let aliases = json!({"<source>": {"first": "canonical", "second": "canonical"}});
    let source = "load('first', a = 'item')\nload('second', b = 'item')\nvalue = [a == b, a.items]";
    assert_eq!(
        run(&aliased_call(source, modules.clone(), aliases.clone())).unwrap(),
        json!({"value": [true, [3]]})
    );
    let error = run(&aliased_call(
        "load('first', 'item')\nitem.items.append(11)\nvalue = 0",
        modules,
        aliases.clone(),
    ))
    .unwrap_err();
    assert!(
        error.to_lowercase().contains("frozen") || error.to_lowercase().contains("immutable"),
        "{error}"
    );
    let modules = BTreeMap::from([(
        "canonical".to_owned(),
        "fail('selected failure')".to_owned(),
    )]);
    let error = run(&aliased_call("load('first', 'value')", modules, aliases)).unwrap_err();
    assert!(error.contains("evaluation `canonical`"), "{error}");
}

#[test]
fn aliases_require_nested_string_maps_and_supplied_endpoints_even_when_unused() {
    let modules = BTreeMap::from([("a".to_owned(), "value = 3".to_owned())]);
    for aliases in [
        json!([]),
        json!({"a": []}),
        json!({"a": {"literal": 3}}),
        json!({"missing": {}}),
        json!({"a": {"literal": "missing"}}),
        json!({"a": {"literal": "<source>"}}),
    ] {
        let error = run(&aliased_call("value = 0", modules.clone(), aliases)).unwrap_err();
        assert!(error.contains("load_aliases"), "{error}");
    }
    for aliases in ["{1: {}}", "{'a': {1: 'a'}}"] {
        let outer = call("value = 0", modules.clone()).replace(
            "bindings =",
            &format!("load_aliases = {aliases}, bindings ="),
        );
        assert!(run(&outer).unwrap_err().contains("load_aliases"));
    }
    let error = run(&aliased_call(
        "load('literal', 'value')",
        modules,
        json!({"a": {"literal": "a"}}),
    ))
    .unwrap_err();
    assert!(error.contains("undeclared module `literal`"), "{error}");
}

#[test]
fn aliases_cannot_open_files_or_grant_ambient_helpers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("module.star");
    std::fs::write(&path, "value = 79").unwrap();
    let aliases = json!({"<source>": {"literal": path.to_string_lossy()}});
    let error = run(&aliased_call(
        "load('literal', 'value')",
        BTreeMap::new(),
        aliases,
    ))
    .unwrap_err();
    assert!(error.contains("load_aliases"), "{error}");
    let modules = BTreeMap::from([(
        "supplied".to_owned(),
        "value = host_file_read('secret')".to_owned(),
    )]);
    let error = run(&aliased_call(
        "load('literal', 'value')",
        modules,
        json!({"<source>": {"literal": "supplied"}}),
    ))
    .unwrap_err();
    assert!(error.contains("not found"), "{error}");
}

#[test]
fn aliases_obey_mapping_size_and_canonical_load_depth_bounds() {
    let modules = BTreeMap::from([("a".to_owned(), "value = 3".to_owned())]);
    let at_limit: serde_json::Map<String, Json> =
        (0..16_384).map(|i| (i.to_string(), json!("a"))).collect();
    assert_eq!(
        run(&aliased_call(
            "value = 0",
            modules.clone(),
            json!({"a": at_limit})
        ))
        .unwrap(),
        json!({"value": 0})
    );
    let too_many_sources: serde_json::Map<String, Json> =
        (0..66).map(|i| (i.to_string(), json!({}))).collect();
    let error = run(&aliased_call(
        "value = 0",
        modules.clone(),
        Json::Object(too_many_sources),
    ))
    .unwrap_err();
    assert!(
        error.contains("load_aliases source count exceeds"),
        "{error}"
    );
    let edges: serde_json::Map<String, Json> =
        (0..16_385).map(|i| (i.to_string(), json!("a"))).collect();
    let error = run(&aliased_call(
        "value = 0",
        modules.clone(),
        json!({"a": edges}),
    ))
    .unwrap_err();
    assert!(error.contains("load_aliases count exceeds"), "{error}");
    let error = run(&aliased_call(
        "value = 0",
        modules,
        json!({"a": {"x".repeat(200_000): "a"}}),
    ))
    .unwrap_err();
    assert!(error.contains("JSON size exceeds"), "{error}");
    let modules = (0..33)
        .map(|i| (i.to_string(), "load(':next', 'value')".to_owned()))
        .collect();
    let mut aliases: serde_json::Map<String, Json> = (0..32)
        .map(|i| (i.to_string(), json!({":next": (i + 1).to_string()})))
        .collect();
    aliases.insert("<source>".to_owned(), json!({":next": "0"}));
    let error = run(&aliased_call(
        "load(':next', 'value')",
        modules,
        Json::Object(aliases),
    ))
    .unwrap_err();
    assert!(error.contains("load depth exceeds 32"), "{error}");
}

#[test]
fn aliased_cycles_report_canonical_source_ids() {
    let modules = BTreeMap::from([
        ("a".to_owned(), "load(':next', 'value')".to_owned()),
        ("b".to_owned(), "load(':next', 'value')".to_owned()),
    ]);
    let aliases = json!({"<source>": {":next": "a"}, "a": {":next": "b"}, "b": {":next": "a"}});
    let error = run(&aliased_call("load(':next', 'value')", modules, aliases)).unwrap_err();
    assert!(
        error.contains("cyclic load: <source> -> a -> b -> a"),
        "{error}"
    );
}

#[test]
fn inherited_module_preamble_functions_use_each_supplied_sources_aliased_loads() {
    let modules = BTreeMap::from([
        ("left".to_owned(), "load(':defs', 'selected')".to_owned()),
        ("right".to_owned(), "load(':defs', 'selected')".to_owned()),
        ("left-defs".to_owned(), "selected = 'left'".to_owned()),
        ("right-defs".to_owned(), "selected = 'right'".to_owned()),
    ]);
    let aliases = json!({"<source>": {":right": "right"}, "left": {":defs": "left-defs"}, "right": {":defs": "right-defs"}});
    let outer = aliased_call("load('left', left = 'emit')\nleft()\nright()\nvalue = 0", modules, aliases)
        .replace("bindings =", "recording = True, preamble = \"load(':right', right = 'emit')\", module_preamble = \"def emit():\\n    record_intent({'name': selected})\", bindings =");
    let result = run(&outer).unwrap();
    assert_eq!(
        result["records"],
        json!([{"name": "left"}, {"name": "right"}])
    );
}

#[test]
fn literal_load_inspection_preserves_source_order_and_duplicate_edges_without_execution() {
    let source = r#"
# load("ignored", "x")
description = 'load("also_ignored", "x")'
load("second", "y")
load(
    "fir\x73t",
    renamed = "x",
)
load("second", "z")
fail("inspection must not evaluate")
"#;
    let outer = format!(
        "result = starlark_loads({})",
        serde_json::to_string(source).unwrap()
    );
    assert_eq!(run(&outer).unwrap(), json!(["second", "first", "second"]));
    assert_eq!(run("result = starlark_loads('x = 1')").unwrap(), json!([]));
    for source in ["load(name, 'x')", "def unfinished("] {
        let outer = format!(
            "result = starlark_loads({})",
            serde_json::to_string(source).unwrap()
        );
        assert!(run(&outer).is_err());
    }
    let oversized = "#".repeat(1024 * 1024 + 1);
    let outer = format!(
        "result = starlark_loads({})",
        serde_json::to_string(&oversized).unwrap()
    );
    assert!(run(&outer).unwrap_err().contains("source"));
}

#[test]
fn caller_preamble_captures_asymmetric_declarations_through_declared_load() {
    let source = r#"
original = {"items": [3, 11], "prefix": "kept"}
result = evaluate_starlark(
    'load("helpers", "emit")\nemit(record, items)\nrecord("direct", 23, active = False)',
    bindings = original,
    preamble = 'records = []\ndef record(name, weight, active = True):\n    records.append({"label": prefix + ":" + name, "score": weight * 7 + 2, "active": active})',
    exports = ["records"],
    modules = {"helpers": 'def emit(callback, values):\n    callback("left", values[0])\n    callback("right", values[1], active = False)'},
)
def check():
    if original != {"items": [3, 11], "prefix": "kept"}:
        fail("bindings were mutated")
check()
"#;
    assert_eq!(
        run(source).unwrap(),
        json!({"records": [
            {"label": "kept:left", "score": 23, "active": true},
            {"label": "kept:right", "score": 79, "active": false},
            {"label": "kept:direct", "score": 163, "active": false},
        ]})
    );
}

#[test]
fn undeclared_load_never_opens_an_existing_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("module.star");
    std::fs::write(&path, "value = 42").unwrap();
    let source = format!(
        "load({}, \"value\")",
        serde_json::to_string(&path.to_string_lossy()).unwrap()
    );
    let error = run(&call(&source, BTreeMap::new())).unwrap_err();
    assert!(error.contains("undeclared module"), "{error}");
}

#[test]
fn ambient_helpers_are_absent_in_root_preamble_and_loads() {
    for expression in [
        "host_file_read(\"secret\")",
        "host_command([\"echo\"])",
        "run_action(argv = [])",
        "evaluate_starlark(\"\")",
    ] {
        let source = format!("value = {expression}");
        let error = run(&call(&source, BTreeMap::new())).unwrap_err();
        assert!(error.contains("not found"), "{error}");
        let error = run(&call(
            "load(\"helper\", \"value\")",
            BTreeMap::from([("helper".to_owned(), source.clone())]),
        ))
        .unwrap_err();
        assert!(error.contains("not found"), "{error}");
        let outer = format!("result = evaluate_starlark(\"\", preamble = {}, bindings = {{}}, exports = [\"value\"], modules = {{}})", serde_json::to_string(&source).unwrap());
        let error = run(&outer).unwrap_err();
        assert!(error.contains("not found"), "{error}");
    }
}

#[test]
fn outer_functions_are_rejected_including_nested_bindings() {
    for binding in ["host_arch", "[host_arch]", "{\"nested\": host_arch}"] {
        let source = format!("result = evaluate_starlark(\"value = f()\", bindings = {{\"f\": {binding}}}, exports = [\"value\"], modules = {{}})");
        let error = run(&source).unwrap_err();
        assert!(error.contains("non-JSON value"), "{error}");
    }
}

#[test]
fn bindings_are_copied_and_not_injected_into_declared_modules() {
    let source = r#"
original = [1]
result = evaluate_starlark("items.append(9)\nvalue = items", bindings = {"items": original}, exports = ["value"], modules = {})
def check():
    if original != [1]:
        fail("outer list mutated")
check()
"#;
    assert_eq!(run(source).unwrap(), json!({"value": [1, 9]}));
    let source = r#"result = evaluate_starlark('load("helper", "value")', bindings = {"hidden": 42}, exports = ["value"], modules = {"helper": "value = hidden"})"#;
    let error = run(source).unwrap_err();
    assert!(error.contains("not found"), "{error}");
}

#[test]
fn non_json_exports_keys_and_cycles_fail_without_lossy_conversion() {
    for (source, expected) in [
        ("def value():\n    return 1", "non-JSON value"),
        ("value = {1: 2}", "keys must be strings"),
        ("value = (1, 2)", "non-JSON value"),
        ("value = []\nvalue.append(value)", "JSON nesting exceeds 64"),
        ("other = 1", "missing export `value`"),
    ] {
        let error = run(&call(source, BTreeMap::new())).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn load_cycles_report_the_exact_chain() {
    let modules = BTreeMap::from([
        ("a".to_owned(), "load(\"b\", \"value\")".to_owned()),
        ("b".to_owned(), "load(\"a\", \"value\")".to_owned()),
    ]);
    let error = run(&call("load(\"a\", \"value\")", modules)).unwrap_err();
    assert!(
        error.contains("cyclic load: <source> -> a -> b -> a"),
        "{error}"
    );
}

#[test]
fn independent_load_errors_have_deterministic_lexical_order() {
    let modules = BTreeMap::from([
        ("a".to_owned(), "fail(\"first failure\")".to_owned()),
        ("z".to_owned(), "fail(\"second failure\")".to_owned()),
    ]);
    let error = run(&call(
        "load(\"z\", z = \"value\")\nload(\"a\", \"value\")",
        modules,
    ))
    .unwrap_err();
    assert!(error.contains("evaluation `a`"), "{error}");
    assert!(error.contains("error: fail: first failure"), "{error}");
    assert!(!error.contains("evaluation `z`"), "{error}");
}

#[test]
fn source_module_output_and_load_depth_bounds_are_enforced() {
    let error = run(&call(&"#".repeat(1_048_577), BTreeMap::new())).unwrap_err();
    assert!(error.contains("source bytes exceed"), "{error}");
    let modules = (0..65).map(|i| (i.to_string(), String::new())).collect();
    let error = run(&call("value = 0", modules)).unwrap_err();
    assert!(error.contains("module count exceeds 64"), "{error}");
    let modules = BTreeMap::from([("large".to_owned(), "#".repeat(1_048_577))]);
    let error = run(&call("value = 0", modules)).unwrap_err();
    assert!(error.contains("source bytes exceed"), "{error}");
    let error = run(&call("value = \"x\" * 200000", BTreeMap::new())).unwrap_err();
    assert!(error.contains("JSON size exceeds limit"), "{error}");
    let modules = (0..33)
        .map(|i| (i.to_string(), format!("load(\"{}\", \"value\")", i + 1)))
        .collect();
    let error = run(&call("load(\"0\", \"value\")", modules)).unwrap_err();
    assert!(error.contains("load depth exceeds 32"), "{error}");
}

#[test]
fn runaway_evaluation_and_recursion_fail() {
    let source = "def work():\n    for i in range(10000000):\n        pass\nvalue = work()";
    let error = run(&call(source, BTreeMap::new())).unwrap_err();
    assert!(error.to_lowercase().contains("tick"), "{error}");
    let error = run(&call("value = \"x\" * 17000000", BTreeMap::new())).unwrap_err();
    assert!(error.to_lowercase().contains("heap"), "{error}");
    let source = "def recurse():\n    return recurse()\nvalue = recurse()";
    let error = run(&call(source, BTreeMap::new())).unwrap_err();
    assert!(
        error.to_lowercase().contains("recurs") || error.to_lowercase().contains("stack"),
        "{error}"
    );
}

#[test]
fn evaluation_requires_available_shared_memory() {
    let resources = std::sync::Arc::new(struo_foundation::ResourcePool::new(
        struo_foundation::ResourceLimits {
            memory_bytes: 1024,
            ..Default::default()
        },
    ));
    let error = struo_frontend::analysis::with_analysis_resources_blocking(resources, || {
        run(&call("value = 1", BTreeMap::new())).unwrap_err()
    });
    assert!(
        error.contains("insufficient available analysis memory"),
        "{error}"
    );
}

#[test]
fn source_defined_declarations_and_schema_supplied_proxy_methods_capture_ordered_calls() {
    let preamble = r#"
calls = []
def module(**attrs):
    calls.append({"kind": "module", "attrs": attrs})
def bazel_dep(**attrs):
    calls.append({"kind": "bazel_dep", "attrs": attrs})
def archive_override(**attrs):
    calls.append({"kind": "archive_override", "attrs": attrs})
def make_tag(usage, name):
    def capture(**attrs):
        calls.append({"kind": "tag", "usage": usage, "tag": name, "attrs": attrs})
    return capture
def use_extension(label, name):
    usage = len(calls)
    calls.append({"kind": "use_extension", "usage": usage, "attrs": {"label": label, "name": name}})
    methods = {tag: make_tag(usage, tag) for tag in tag_names}
    return struct(usage = usage, **methods)
def use_repo(proxy, *names):
    calls.append({"kind": "use_repo", "usage": proxy.usage, "attrs": {"names": list(names)}})
"#;
    let source = r#"
module(name = "root", version = "3")
bazel_dep(name = "left", version = "1.2")
archive_override(module_name = "left", urls = ["declared-only"])
first = use_extension("extensions", "first")
second = use_extension("extensions", "second")
second.install(name = "second-tag", count = 11)
first.configure(enabled = False)
first.install(name = "first-tag", count = 3)
use_repo(second, "right", "extra")
use_repo(first, "left")
"#;
    let outer = format!(
        "result = evaluate_starlark({}, preamble = {}, bindings = {{\"tag_names\": [\"install\", \"configure\"]}}, exports = [\"calls\"], modules = {{}})",
        serde_json::to_string(source).unwrap(), serde_json::to_string(preamble).unwrap(),
    );
    assert_eq!(
        run(&outer).unwrap(),
        json!({"calls": [
            {"kind": "module", "attrs": {"name": "root", "version": "3"}},
            {"kind": "bazel_dep", "attrs": {"name": "left", "version": "1.2"}},
            {"kind": "archive_override", "attrs": {"module_name": "left", "urls": ["declared-only"]}},
            {"kind": "use_extension", "usage": 3, "attrs": {"label": "extensions", "name": "first"}},
            {"kind": "use_extension", "usage": 4, "attrs": {"label": "extensions", "name": "second"}},
            {"kind": "tag", "usage": 4, "tag": "install", "attrs": {"name": "second-tag", "count": 11}},
            {"kind": "tag", "usage": 3, "tag": "configure", "attrs": {"enabled": false}},
            {"kind": "tag", "usage": 3, "tag": "install", "attrs": {"name": "first-tag", "count": 3}},
            {"kind": "use_repo", "usage": 4, "attrs": {"names": ["right", "extra"]}},
            {"kind": "use_repo", "usage": 3, "attrs": {"names": ["left"]}},
        ]})
    );
    let unknown = outer.replace("second.install", "second.not_declared");
    let error = run(&unknown).unwrap_err();
    assert!(error.contains("not_declared"), "{error}");
}

#[test]
fn captured_runtime_error_preserves_only_ordered_state_before_the_failure() {
    let source = r#"
result = evaluate_starlark(
    'record("first", 3)\nproxy = request("second", 11)\nproxy.unknown(name = "stop")\nrecord("after", 23)\nafter = True',
    preamble = 'calls = []\ndef record(name, weight):\n    calls.append({"name": name, "weight": weight})\ndef request(name, weight):\n    record(name, weight)\n    return struct()',
    bindings = {}, exports = ["calls", "after", "absent"], modules = {},
    capture_errors = True,
)
"#;
    let result = run(source).unwrap();
    assert_eq!(
        result["exports"],
        json!({"calls": [
            {"name": "first", "weight": 3}, {"name": "second", "weight": 11},
        ]})
    );
    assert!(result["error"].as_str().unwrap().contains("unknown"));
    for ordinary in [
        source.replace("capture_errors = True,", ""),
        source.replace("capture_errors = True", "capture_errors = False"),
    ] {
        let error = run(&ordinary).unwrap_err();
        assert!(error.contains("unknown"), "{error}");
    }
}

#[test]
fn captured_dependency_runtime_errors_preserve_records_without_running_the_root() {
    let modules = BTreeMap::from([
        (
            "first".to_owned(),
            "record_intent('first')\nvalue = 7".to_owned(),
        ),
        (
            "nested".to_owned(),
            "record_intent('nested')\nfail('unsupported nested declaration')".to_owned(),
        ),
        (
            "second".to_owned(),
            "load('nested', 'value')\nrecord_intent('unreachable module')".to_owned(),
        ),
    ]);
    let source = "load('first', a = 'value')\nload('second', b = 'value')\nrecord_intent('unreachable root')\nvalue = a + b";
    let outer = call(source, modules.clone()).replace(
        "bindings =",
        "recording = True, capture_errors = True, bindings =",
    );
    let result = run(&outer).unwrap();
    assert_eq!(result["exports"], json!({}));
    assert_eq!(result["records"], json!(["first", "nested"]));
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("evaluation `nested`"), "{error}");
    assert!(error.contains("unsupported nested declaration"), "{error}");
    assert!(run(&outer.replace("capture_errors = True", "capture_errors = False")).is_err());
    for module in [
        "value = (",
        "load('absent', 'value')",
        "value = unknown",
        "def work():\n    for i in range(10000000):\n        pass\nvalue = work()",
    ] {
        let outer = call(
            "load('bad', 'value')",
            BTreeMap::from([("bad".to_owned(), module.to_owned())]),
        )
        .replace("bindings =", "capture_errors = True, bindings =");
        assert!(
            run(&outer).is_err(),
            "captured fatal dependency failure: {module}"
        );
    }
}

#[test]
fn capture_success_has_a_null_error_and_only_available_requested_exports() {
    let source = r#"result = evaluate_starlark("value = 31\nother = 19", bindings = {}, exports = ["value", "missing"], modules = {}, capture_errors = True)"#;
    assert_eq!(
        run(source).unwrap(),
        json!({"exports": {"value": 31}, "error": null})
    );
}

#[test]
fn error_capture_does_not_bypass_source_module_runtime_or_output_bounds() {
    for (source, modules, expected) in [
        (
            "#".repeat(1_048_577),
            BTreeMap::new(),
            "source bytes exceed",
        ),
        (
            "value = 1".to_owned(),
            (0..65).map(|i| (i.to_string(), String::new())).collect(),
            "module count exceeds",
        ),
        (
            "def work():\n    for i in range(10000000):\n        pass\nvalue = work()".to_owned(),
            BTreeMap::new(),
            "tick",
        ),
        (
            "value = \"x\" * 17000000".to_owned(),
            BTreeMap::new(),
            "heap",
        ),
        (
            "value = \"x\" * 200000\nfail(\"stop\")".to_owned(),
            BTreeMap::new(),
            "JSON size exceeds",
        ),
        (
            "def value():\n    pass\nfail(\"stop\")".to_owned(),
            BTreeMap::new(),
            "non-JSON value",
        ),
    ] {
        let outer =
            call(&source, modules).replace("bindings =", "capture_errors = True, bindings =");
        let error = run(&outer).unwrap_err();
        assert!(error.contains(expected), "expected {expected}: {error}");
    }
}

#[test]
fn captured_error_text_is_utf8_bounded_and_shares_the_output_budget() {
    let source = "value = 7\nfail(\"é\" * 100000)";
    let outer =
        call(source, BTreeMap::new()).replace("bindings =", "capture_errors = True, bindings =");
    let result = run(&outer).unwrap();
    assert_eq!(result["exports"], json!({"value": 7}));
    let error = result["error"].as_str().unwrap();
    assert!(error.len() <= 16 * 1024);
    assert!(error.ends_with("..."), "{}", error.len());
    let source = "value = \"x\" * 160000\nfail(\"é\" * 100000)";
    let outer =
        call(source, BTreeMap::new()).replace("bindings =", "capture_errors = True, bindings =");
    let error = run(&outer).unwrap_err();
    assert!(error.contains("JSON size exceeds limit"), "{error}");
}

#[allow(clippy::needless_pass_by_value)]
fn recording_call(
    source: &str,
    modules: BTreeMap<String, String>,
    module_preamble: &str,
) -> String {
    format!(
        "result = evaluate_starlark({}, bindings = {{}}, exports = [\"value\"], modules = {}, module_preamble = {}, recording = True)",
        serde_json::to_string(source).unwrap(), serde_json::to_string(&modules).unwrap(),
        serde_json::to_string(module_preamble).unwrap(),
    )
}

#[test]
fn frozen_loaded_functions_record_into_the_current_invocation_in_interleaved_order() {
    let modules = BTreeMap::from([
        (
            "a".to_owned(),
            "emit(\"load-a\", 3)\ndef first():\n    emit(\"call-a\", 11)".to_owned(),
        ),
        (
            "b".to_owned(),
            "emit(\"load-b\", 5)\ndef second():\n    emit(\"call-b\", 23)".to_owned(),
        ),
    ]);
    let preamble = "def emit(label, weight):\n    record_intent({\"label\": label, \"score\": weight * 7 + 2})";
    let source = "load(\"b\", \"second\")\nload(\"a\", \"first\")\nsecond()\nrecord_intent({\"label\": \"root\", \"score\": 73})\nfirst()\nsecond()\nvalue = recorded_intents()\nvalue.append({\"snapshot-only\": True})";
    let result = run(&recording_call(source, modules, preamble)).unwrap();
    let records = json!([
        {"label": "load-a", "score": 23}, {"label": "load-b", "score": 37},
        {"label": "call-b", "score": 163}, {"label": "root", "score": 73},
        {"label": "call-a", "score": 79}, {"label": "call-b", "score": 163},
    ]);
    assert_eq!(result["records"], records);
    let mut snapshot = records.as_array().unwrap().clone();
    snapshot.push(json!({"snapshot-only": true}));
    assert_eq!(result["exports"], json!({"value": snapshot}));
    assert!(result.get("error").is_none());
}

#[test]
fn recording_is_opt_in_and_isolated_between_invocations_even_after_failure() {
    let first = recording_call(
        "record_intent(31)\nvalue = recorded_intents()",
        BTreeMap::new(),
        "",
    );
    let second = recording_call("value = recorded_intents()", BTreeMap::new(), "");
    let source = format!("{first}\nfirst = result\n{second}\nresult = [first, result]");
    assert_eq!(
        run(&source).unwrap(),
        json!([
            {"exports": {"value": [31]}, "records": [31]},
            {"exports": {"value": []}, "records": []},
        ])
    );
    for source in ["record_intent(1)", "value = recorded_intents()"] {
        let error = run(&call(source, BTreeMap::new())).unwrap_err();
        assert!(error.contains("not found"), "{error}");
    }
    let failing = recording_call("record_intent(19)\nfail(\"stop\")", BTreeMap::new(), "")
        .replace("bindings =", "capture_errors = True, bindings =");
    let outer = format!("{failing}\nfirst = result\n{second}\nresult = [first, result]");
    let result = run(&outer).unwrap();
    assert_eq!(result[0]["records"], json!([19]));
    assert_eq!(result[1], json!({"exports": {"value": []}, "records": []}));
}

#[test]
fn recording_survives_root_failure_when_a_frozen_function_calls_the_common_api() {
    let modules = BTreeMap::from([(
        "helper".to_owned(),
        "def emit():\n    common(\"before\")\n    fail(\"stop\")\n    common(\"after\")".to_owned(),
    )]);
    let source = "load(\"helper\", \"emit\")\nvalue = 7\nemit()";
    let outer = recording_call(
        source,
        modules,
        "def common(name):\n    record_intent({\"name\": name})",
    )
    .replace("bindings =", "capture_errors = True, bindings =");
    let result = run(&outer).unwrap();
    assert_eq!(result["records"], json!([{"name": "before"}]));
    assert_eq!(result["exports"], json!({"value": 7}));
    assert!(result["error"].as_str().unwrap().contains("stop"));
}

#[test]
fn recording_and_snapshots_share_bounded_json_bytes_nodes_and_exports() {
    for source in [
        "record_intent(\"x\" * 200000)\nvalue = 0",
        "record_intent(\"x\" * 100000)\nvalue = \"x\" * 100000",
        "record_intent(\"x\" * 100000)\nvalue = recorded_intents()",
        "record_intent([None] * 65536)\nvalue = 0",
        "record_intent({1: 2})\nvalue = 0",
    ] {
        let outer = recording_call(source, BTreeMap::new(), "")
            .replace("bindings =", "capture_errors = True, bindings =");
        let error = run(&outer).unwrap_err();
        assert!(error.contains("JSON"), "{error}");
    }
    let modules = BTreeMap::from([
        (
            "a".to_owned(),
            "record_intent(\"x\" * 100000)\nvalue = 1".to_owned(),
        ),
        (
            "b".to_owned(),
            "record_intent(\"x\" * 100000)\nvalue = 2".to_owned(),
        ),
    ]);
    let outer = recording_call(
        "load(\"a\", a = \"value\")\nload(\"b\", \"value\")",
        modules,
        "",
    );
    let error = run(&outer).unwrap_err();
    assert!(error.contains("JSON"), "{error}");
}

#[test]
fn common_module_preamble_has_no_host_capabilities_and_counts_per_module() {
    let modules = BTreeMap::from([("helper".to_owned(), "value = 1".to_owned())]);
    let outer = recording_call(
        "load(\"helper\", \"value\")",
        modules,
        "host_file_read(\"secret\")",
    );
    let error = run(&outer).unwrap_err();
    assert!(error.contains("not found"), "{error}");
    let modules = BTreeMap::from([
        ("a".to_owned(), "value = 1".to_owned()),
        ("b".to_owned(), "value = 2".to_owned()),
    ]);
    let outer = recording_call("value = 1", modules, &"#".repeat(600_000));
    let error = run(&outer).unwrap_err();
    assert!(error.contains("source bytes exceed"), "{error}");
}

#[test]
fn capture_errors_propagates_scope_validation_instead_of_returning_partial_exports() {
    let source = "value = 7\nvalue = unresolved_global";
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("scope.star", source.to_owned(), &Dialect::Standard).unwrap();
        let error = Evaluator::new(&module)
            .eval_module(ast, &globals_for_prelude())
            .unwrap_err();
        assert!(
            matches!(error.kind(), starlark::ErrorKind::Scope(_)),
            "{error}"
        );
    });
    for recording in [false, true] {
        let outer = call(source, BTreeMap::new()).replace(
            "bindings =",
            &format!(
                "capture_errors = True, recording = {}, bindings =",
                if recording { "True" } else { "False" }
            ),
        );
        let error = run(&outer).unwrap_err();
        assert!(error.contains("unresolved_global"), "{error}");
    }
}

#[test]
fn capture_errors_propagates_actual_call_stack_exhaustion() {
    let mut source = String::new();
    for index in 0..96 {
        write!(source,
            "def step_{index}(remaining):\n    if remaining == 0:\n        return {index}\n    return step_{}(remaining - 1) + 1\n",
            index + 1,
        ).unwrap();
    }
    source.push_str("def step_96(remaining):\n    return remaining\nvalue = step_0(96)");
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("stack.star", source.clone(), &Dialect::Standard).unwrap();
        let mut evaluator = Evaluator::new(&module);
        evaluator.set_max_callstack_size(64).unwrap();
        let error = evaluator
            .eval_module(ast, &globals_for_prelude())
            .unwrap_err();
        assert!(
            matches!(error.kind(), starlark::ErrorKind::StackOverflow(_)),
            "{error}"
        );
    });
    for recording in [false, true] {
        let outer = call(&source, BTreeMap::new()).replace(
            "bindings =",
            &format!(
                "capture_errors = True, recording = {}, bindings =",
                if recording { "True" } else { "False" }
            ),
        );
        let error = run(&outer).unwrap_err();
        assert!(error.contains("Starlark call stack overflow"), "{error}");
    }
}

#[test]
fn opaque_records_keep_duplicate_looking_instances_distinct_and_copy_named_fields() {
    let source = r#"
fields = {"name": "same", "weight": 11}
first = opaque_record(fields)
second = opaque_record(fields)
fields["weight"] = 23
def unique(records):
    seen = []
    for record in records:
        if record not in seen:
            seen.append(record)
    return seen
value = [first == first, first == second, len(unique([first, second, first])), first.name, first.weight, second.weight, sorted(dir(first))]
"#;
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": [true, false, 2, "same", 11, 11, ["name", "weight"]]})
    );
    let error = run("result = opaque_record({})").unwrap_err();
    assert!(error.contains("not found"), "{error}");
}

#[test]
fn opaque_record_attributes_are_immutable_but_unfrozen_nested_values_are_not() {
    let source =
        "item = opaque_record({\"items\": [3]})\nitem.items.append(11)\nvalue = item.items";
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": [3, 11]})
    );
    for statement in ["item.name = \"changed\"", "item.extra = 3"] {
        let source = format!(
            "item = opaque_record({{\"name\": \"original\"}})\n{statement}\nvalue = item.name"
        );
        assert!(run(&call(&source, BTreeMap::new())).is_err());
    }
}

#[test]
fn imported_opaque_records_preserve_identity_and_normal_recursive_freezing() {
    let modules = BTreeMap::from([("context".to_owned(), "first = opaque_record({\"name\": \"same\", \"items\": [3, 11]})\nalias = first\nsecond = opaque_record({\"name\": \"same\", \"items\": [3, 11]})\ndef read():\n    return first.items".to_owned())]);
    let source = "load(\"context\", \"first\", \"alias\", \"second\", \"read\")\nvalue = [first == alias, first == second, first.name, read()]";
    assert_eq!(
        run(&call(source, modules.clone())).unwrap(),
        json!({"value": [true, false, "same", [3, 11]]})
    );
    let error = run(&call(
        "load(\"context\", \"first\")\nfirst.items.append(23)\nvalue = first.items",
        modules,
    ))
    .unwrap_err();
    assert!(
        error.to_lowercase().contains("frozen") || error.to_lowercase().contains("immutable"),
        "{error}"
    );
}

#[test]
fn opaque_records_require_explicit_json_field_extraction_for_exports_and_recording() {
    for source in [
        "value = opaque_record({\"name\": \"hidden\"})",
        "value = {\"nested\": opaque_record({\"name\": \"hidden\"})}",
    ] {
        let outer = call(source, BTreeMap::new())
            .replace("bindings =", "capture_errors = True, bindings =");
        let error = run(&outer).unwrap_err();
        assert!(
            error.contains("non-JSON value of type `opaque_record`"),
            "{error}"
        );
    }
    let source = "item = opaque_record({\"name\": \"hidden\"})\nrecord_intent(item)\nvalue = 1";
    let outer = recording_call(source, BTreeMap::new(), "")
        .replace("bindings =", "capture_errors = True, bindings =");
    let error = run(&outer).unwrap_err();
    assert!(error.contains("recording JSON"), "{error}");
    let source = "item = opaque_record({\"name\": \"selected\", \"items\": [3, 11]})\nrecord_intent({\"name\": item.name})\nvalue = item.items";
    assert_eq!(
        run(&recording_call(source, BTreeMap::new(), "")).unwrap(),
        json!({"exports": {"value": [3, 11]}, "records": [{"name": "selected"}]})
    );
}

#[test]
fn opaque_record_construction_rejects_invalid_and_excessive_named_fields() {
    for (source, expected) in [
        ("value = opaque_record([])", "dictionary"),
        ("value = opaque_record({1: 2})", "strings"),
        (
            "value = opaque_record({str(i): i for i in range(257)})",
            "field count exceeds",
        ),
        ("value = opaque_record({\"x\" * 200000: 1})", "JSON"),
    ] {
        let error = run(&call(source, BTreeMap::new())).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    for recording in [false, true] {
        let source = "value = 7\nitem = opaque_record({str(i): i for i in range(257)})";
        let outer = if recording {
            recording_call(source, BTreeMap::new(), "")
        } else {
            call(source, BTreeMap::new())
        }
        .replace("bindings =", "capture_errors = True, bindings =");
        let error = run(&outer).unwrap_err();
        assert!(error.contains("field count exceeds"), "{error}");
    }
}

#[test]
fn invocation_proxy_captures_unknown_members_before_a_schema_is_known() {
    let source = r#"
def handler(member, args, kwargs):
    record_intent({"member": member, "args": args, "kwargs": kwargs})
    return len(args) + len(kwargs)
proxy = invocation_proxy({"usage": "selected"}, handler)
first = proxy.not_in_a_schema(3, 11, enabled = False)
second = getattr(proxy, "later_discovered")(name = "second")
value = [proxy.usage, first, second]
"#;
    assert_eq!(
        run(&recording_call(source, BTreeMap::new(), "")).unwrap(),
        json!({
            "exports": {"value": ["selected", 3, 1]},
            "records": [
                {"member": "not_in_a_schema", "args": [3, 11], "kwargs": {"enabled": false}},
                {"member": "later_discovered", "args": [], "kwargs": {"name": "second"}},
            ],
        })
    );
}

#[test]
fn imported_proxy_and_bound_members_invoke_frozen_inner_handlers_in_current_recording_context() {
    let module = r#"
def handler(member, args, kwargs):
    record_intent({"member": member, "args": args, "kwargs": kwargs})
    return kwargs.get("result", 19)
proxy = invocation_proxy({"usage": "imported", "items": [3]}, handler)
bound = proxy.saved_before_freeze
"#;
    let modules = BTreeMap::from([("helper".to_owned(), module.to_owned())]);
    let source = "load(\"helper\", \"proxy\", \"bound\", \"handler\")\nfirst = bound(3, result = 11)\nsecond = proxy.created_after_freeze(*[5, 7], **{\"result\": 23})\nlocal = invocation_proxy({}, handler)\nthird = local.local_call()\nvalue = [proxy.usage, first, second, third, proxy.items]";
    assert_eq!(
        run(&recording_call(source, modules.clone(), "")).unwrap(),
        json!({
            "exports": {"value": ["imported", 11, 23, 19, [3]]},
            "records": [
                {"member": "saved_before_freeze", "args": [3], "kwargs": {"result": 11}},
                {"member": "created_after_freeze", "args": [5, 7], "kwargs": {"result": 23}},
                {"member": "local_call", "args": [], "kwargs": {}},
            ],
        })
    );
    let error = run(&recording_call(
        "load(\"helper\", \"proxy\")\nproxy.items.append(11)\nvalue = 1",
        modules,
        "",
    ))
    .unwrap_err();
    assert!(
        error.to_lowercase().contains("frozen") || error.to_lowercase().contains("immutable"),
        "{error}"
    );
}

#[test]
fn proxy_explicit_fields_shadow_dispatch_are_copied_and_cannot_be_assigned() {
    let source = r#"
def handler(member, args, kwargs):
    fail("handler must not run for an explicit field")
def field_function(value):
    return value + 7
fields = {"name": "kept", "invoke": field_function}
proxy = invocation_proxy(fields, handler)
fields["name"] = "changed"
value = [proxy.name, proxy.invoke(11), sorted(dir(proxy))]
"#;
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": ["kept", 18, ["invoke", "name"]]})
    );
    for statement in ["proxy.name = 1", "proxy.unknown = 1"] {
        let source = format!("def handler(member, args, kwargs):\n    return 1\nproxy = invocation_proxy({{\"name\": \"kept\"}}, handler)\n{statement}\nvalue = 1");
        assert!(run(&call(&source, BTreeMap::new())).is_err());
    }
}

#[test]
fn invocation_proxy_is_isolated_non_json_and_requires_source_defined_handlers() {
    for handler in ["None", "31", "[]", "len", "struct"] {
        let source = format!("value = invocation_proxy({{}}, {handler})");
        let error = run(&call(&source, BTreeMap::new())).unwrap_err();
        assert!(error.contains("source-defined"), "{error}");
    }
    let error = run("result = invocation_proxy({}, None)").unwrap_err();
    assert!(error.contains("not found"), "{error}");
    for result in ["proxy", "proxy.member", "{\"nested\": proxy}"] {
        let source = format!("def handler(member, args, kwargs):\n    return 1\nproxy = invocation_proxy({{}}, handler)\nvalue = {result}");
        let error = run(&call(&source, BTreeMap::new())).unwrap_err();
        assert!(error.contains("non-JSON value"), "{error}");
    }
}

#[test]
fn proxy_field_member_and_argument_limits_are_fatal_even_with_error_capture() {
    for recording in [false, true] {
        for statement in [
            "proxy = invocation_proxy({str(i): i for i in range(257)}, handler)",
            "proxy = invocation_proxy({\"x\" * 1025: 1}, handler)",
            "getattr(proxy, \"x\" * 1025)()",
            "proxy.member(*range(257))",
            "proxy.member(**{str(i): i for i in range(257)})",
            "proxy.member(**{\"x\" * 1025: 1})",
            "def many():\n    for i in range(70000):\n        proxy.member()\nmany()",
        ] {
            let source = format!("def handler(member, args, kwargs):\n    return 1\nvalue = 7\nproxy = invocation_proxy({{}}, handler)\n{statement}");
            let outer = if recording {
                recording_call(&source, BTreeMap::new(), "")
            } else {
                call(&source, BTreeMap::new())
            }
            .replace("bindings =", "capture_errors = True, bindings =");
            assert!(run(&outer).is_err(), "limit was captured: {statement}");
        }
    }
}

#[test]
fn proxy_source_handler_failure_captures_only_prior_invocations() {
    let source = r#"
def handler(member, args, kwargs):
    record_intent({"member": member, "args": args, "kwargs": kwargs})
    if member == "stop":
        fail("late validation stopped evaluation")
proxy = invocation_proxy({}, handler)
proxy.before(3)
proxy.stop(reason = "schema")
proxy.after(11)
value = 1
"#;
    let outer = recording_call(source, BTreeMap::new(), "")
        .replace("bindings =", "capture_errors = True, bindings =");
    let result = run(&outer).unwrap();
    assert_eq!(result["exports"], json!({}));
    assert_eq!(
        result["records"],
        json!([
            {"member": "before", "args": [3], "kwargs": {}},
            {"member": "stop", "args": [], "kwargs": {"reason": "schema"}},
        ])
    );
    assert!(result["error"]
        .as_str()
        .unwrap()
        .contains("late validation"));
    for invalid in ["proxy.invalid(**[])", "proxy.invalid(*None)"] {
        let source = format!("def handler(member, args, kwargs):\n    record_intent({{\"member\": member}})\nvalue = 7\nproxy = invocation_proxy({{}}, handler)\nproxy.before()\n{invalid}");
        let outer = recording_call(&source, BTreeMap::new(), "")
            .replace("bindings =", "capture_errors = True, bindings =");
        let result = run(&outer).unwrap();
        assert_eq!(result["exports"], json!({"value": 7}));
        assert_eq!(result["records"], json!([{"member": "before"}]));
        assert!(result["error"].is_string());
    }
}

#[test]
fn opaque_lookup_preserves_asymmetric_values_falsey_entries_and_missing_defaults() {
    let source = r#"
original = {"left": 3, "right": 11, "zero": 0, "false": False, "none": None, "empty": "", "get": 23}
lookup = opaque_lookup(original)
original["left"] = 19
original["new"] = 31
value = [lookup["left"], lookup.get("right"), lookup.get("zero", 79), lookup.get("false", True), lookup.get("none", 79), lookup.get("empty", "fallback"), lookup.get("missing"), lookup.get("missing", 79), lookup.get(key = "missing", default = False), lookup["get"], "zero" in lookup, "none" in lookup, "missing" in lookup, "new" in lookup, bool(lookup), bool(opaque_lookup({}))]
"#;
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": [3, 11, 0, false, null, "", null, 79, false, 23, true, true, false, false, true, true]})
    );
    let error = run("result = opaque_lookup({})").unwrap_err();
    assert!(error.contains("not found"), "{error}");
}

#[test]
fn opaque_lookup_missing_indexes_and_invalid_keys_are_capturable_runtime_failures() {
    for expression in [
        "lookup[\"missing\"]",
        "lookup[7]",
        "lookup.get([])",
        "7 in lookup",
        "lookup.get(\"x\" * 1025)",
    ] {
        let source = format!("value = 23\nlookup = opaque_lookup({{\"left\": 3}})\nfailed = {expression}\nvalue = 79");
        let outer = call(&source, BTreeMap::new())
            .replace("bindings =", "capture_errors = True, bindings =");
        let result = run(&outer).unwrap();
        assert_eq!(result["exports"], json!({"value": 23}), "{expression}");
        assert!(result["error"].is_string(), "{expression}");
        assert!(
            run(&call(&source, BTreeMap::new())).is_err(),
            "{expression}"
        );
    }
}

#[test]
fn opaque_lookup_denies_length_iteration_mutation_and_implicit_protocols() {
    for statement in [
        "result = len(lookup)",
        "result = list(lookup)",
        "result = tuple(lookup)",
        "result = dict(lookup)",
        "result = [key for key in lookup]",
        "lookup[\"left\"] = 11",
        "lookup.get = None",
        "lookup.clear()",
        "lookup.keys()",
        "result = lookup.left",
    ] {
        let source = format!("lookup = opaque_lookup({{\"left\": 3}})\n{statement}\nvalue = 79");
        assert!(run(&call(&source, BTreeMap::new())).is_err(), "{statement}");
    }
}

#[test]
fn opaque_lookup_preserves_identity_and_normal_recursive_module_freezing() {
    let source = "items = [3]\nlookup = opaque_lookup({\"items\": items})\nitems.append(11)\nalias = lookup\nother = opaque_lookup({\"items\": items})\nvalue = [lookup == alias, lookup == other, lookup[\"items\"]]";
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": [true, false, [3, 11]]})
    );
    let modules = BTreeMap::from([("context".to_owned(), "lookup = opaque_lookup({\"left\": 3, \"right\": 11, \"items\": [5, 7]})\nalias = lookup\nother = opaque_lookup({\"left\": 3, \"right\": 11, \"items\": [5, 7]})\ndef read():\n    return lookup.get(\"right\")".to_owned())]);
    let source = "load(\"context\", \"lookup\", \"alias\", \"other\", \"read\")\nvalue = [lookup == alias, lookup == other, lookup[\"left\"], read(), lookup[\"items\"], \"right\" in lookup]";
    assert_eq!(
        run(&call(source, modules.clone())).unwrap(),
        json!({"value": [true, false, 3, 11, [5, 7], true]})
    );
    let error = run(&call(
        "load(\"context\", \"lookup\")\nlookup[\"items\"].append(23)\nvalue = 79",
        modules,
    ))
    .unwrap_err();
    assert!(
        error.to_lowercase().contains("frozen") || error.to_lowercase().contains("immutable"),
        "{error}"
    );
}

#[test]
fn opaque_lookup_requires_explicit_json_extraction_for_exports_and_recording() {
    for value in ["lookup", "{\"nested\": lookup}", "lookup.get"] {
        let source = format!("lookup = opaque_lookup({{\"left\": 3}})\nvalue = {value}");
        let error = run(&call(&source, BTreeMap::new())).unwrap_err();
        assert!(error.contains("non-JSON value"), "{error}");
    }
    let source = "lookup = opaque_lookup({\"left\": 3})\nrecord_intent(lookup)\nvalue = 79";
    let outer = recording_call(source, BTreeMap::new(), "")
        .replace("bindings =", "capture_errors = True, bindings =");
    let error = run(&outer).unwrap_err();
    assert!(error.contains("recording JSON"), "{error}");
    let source = "lookup = opaque_lookup({\"left\": 3, \"right\": 11})\nrecord_intent({\"selected\": lookup.get(\"right\")})\nvalue = lookup[\"left\"]";
    assert_eq!(
        run(&recording_call(source, BTreeMap::new(), "")).unwrap(),
        json!({"exports": {"value": 3}, "records": [{"selected": 11}]})
    );
}

#[test]
fn opaque_lookup_malformed_inputs_are_runtime_errors_but_admission_limits_are_fatal() {
    let source = "lookup = opaque_lookup({str(i): i for i in range(256)})\nwide = opaque_lookup({\"x\" * 1024: 79})\nvalue = [lookup[\"0\"], lookup[\"255\"], wide.get(\"x\" * 1024)]";
    assert_eq!(
        run(&call(source, BTreeMap::new())).unwrap(),
        json!({"value": [0, 255, 79]})
    );
    for expression in ["opaque_lookup([])", "opaque_lookup({7: 11})"] {
        let source = format!("value = 23\nlookup = {expression}");
        let outer = call(&source, BTreeMap::new())
            .replace("bindings =", "capture_errors = True, bindings =");
        let result = run(&outer).unwrap();
        assert_eq!(result["exports"], json!({"value": 23}));
        assert!(result["error"].is_string());
    }
    for recording in [false, true] {
        for statement in [
            "lookup = opaque_lookup({str(i): i for i in range(257)})",
            "lookup = opaque_lookup({\"x\" * 1025: 3})",
            "def many():\n    for i in range(70000):\n        opaque_lookup({})\nmany()",
        ] {
            let source = format!("value = 23\n{statement}");
            let outer = if recording {
                recording_call(&source, BTreeMap::new(), "")
            } else {
                call(&source, BTreeMap::new())
            }
            .replace("bindings =", "capture_errors = True, bindings =");
            let error = run(&outer).unwrap_err();
            assert!(error.contains("recording JSON"), "{statement}: {error}");
        }
    }
}
