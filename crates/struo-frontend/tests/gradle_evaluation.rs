use serde_json::{json, Value};
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use struo_frontend::analysis::globals_for_prelude;

fn evaluate(script: &str, path: &str) -> Result<Value, String> {
    let source = format!(
        "{}\n{}\n{}\nresult = _gradle_eval_program(_gradle_syntax_program({}, {}), dispatch, 'project', context = {{'path': {}, 'events': []}})['events']\n",
        include_str!("../prelude/gradle_syntax.star"),
        include_str!("../prelude/gradle_evaluation.star"),
        r"
def _gradle_dsl_fail(path, message):
    fail('gradle_dsl_unsupported: ' + path + ': ' + message)

def dispatch(state, mode, receiver, name, args, closure):
    if mode == 'get':
        if name == 'dimensions':
            return state.setdefault('properties', {'dimensions': []})['dimensions']
        if name == 'container':
            return 'container-id'
        if name in ['record', 'configure', 'later', 'earlier', 'value', 'effect', 'twice', 'get']:
            return _gradle_eval_method(receiver, name)
        fail('Unexpected property: ' + name)
    if mode == 'set' and name == 'dimensions':
        state.setdefault('properties', {})['dimensions'] = args[0]
        return None
    if mode == 'call':
        if name == 'value':
            return args[0]
        if name == 'effect':
            state['events'].append(args[0])
            return args[0]
        if name == 'record':
            state['events'].append(args)
            return None
        if name == 'get':
            return receiver
        if name in ['getting', 'creating']:
            result = receiver + ':' + args[0]
            if closure != None:
                _gradle_eval_schedule(state, closure, result)
            return result
        if name == 'twice':
            _gradle_eval_schedule(state, closure, receiver, ['first'])
            _gradle_eval_schedule(state, closure, receiver, ['second'])
            return None
        if name in ['configure', 'later', 'earlier', 'invoke']:
            _gradle_eval_schedule(state, closure, receiver, args, deferred = name in ['later', 'earlier'], priority = -10 if name == 'earlier' else 0)
            return None
    fail('Unexpected operation: ' + mode + ' ' + name)
",
        json!(script),
        json!(path),
        json!(path),
    );
    Module::with_temp_heap(|module| {
        let ast = AstModule::parse("gradle-evaluation.star", source, &Dialect::Standard)
            .map_err(|error| error.to_string())?;
        Evaluator::new(&module)
            .eval_module(ast, &globals_for_prelude())
            .map_err(|error| format!("{error:#}"))?;
        serde_json::from_str(&module.get("result").unwrap().to_json().unwrap())
            .map_err(|error| error.to_string())
    })
}

#[test]
fn gradle_evaluator_preserves_execution_order_capture_and_conditional_branches() {
    let script = r#"
var version = "1"
configure {
    record("immediate", version)
    later { record("late", version) }
    later { record("second", version) }
    earlier { record("early", version) }
    record(effect("left"), effect("right"))
}
version = "2"
if (false) { record("incorrect") } else { record("else") }
if (true) { record("then") } else { record("incorrect") }
record(false && effect(true), true || effect(false), "selected" ?: effect("incorrect"))
record("v${version}", 7 - 2 * 3, (7 - 2) * 3)
"#;
    assert_eq!(
        evaluate(script, "build.gradle.kts").unwrap(),
        json!([
            ["immediate", "1"],
            "left",
            "right",
            ["left", "right"],
            ["else"],
            ["then"],
            [false, true, "selected"],
            ["v2", 1, 15],
            ["early", "2"],
            ["late", "2"],
            ["second", "2"]
        ])
    );
}

#[test]
fn gradle_evaluator_rejects_unmodeled_executed_operations() {
    assert!(evaluate("unknown()", "build.gradle.kts")
        .unwrap_err()
        .contains("Unexpected property"));
    assert_eq!(
        evaluate("if (false) { unknown() }\nrecord(1)", "build.gradle.kts").unwrap(),
        json!([[1]])
    );
    assert!(evaluate(
        "val value = listOf(1)\nrecord(\"$value\")",
        "build.gradle.kts"
    )
    .unwrap_err()
    .contains("object string conversion"));
    assert!(evaluate("record(listOf(elements = 1))", "build.gradle.kts")
        .unwrap_err()
        .contains("Named listOf varargs"));
}

#[test]
fn gradle_evaluator_named_receivers_delegates_and_lazy_callbacks_share_values() {
    let script = r#"
configure {
    val commonMain by getting
    val sharedMain by creating { record("configured") }
    record(commonMain, sharedMain.get())
    twice { variant -> record(variant, commonMain) }
    configure("implicit") { record(it) }
    container { record(container.get()) }
}
"#;
    assert_eq!(
        evaluate(script, "build.gradle.kts").unwrap(),
        json!([
            ["configured"],
            ["project:commonMain", "project:sharedMain"],
            ["first", "project:commonMain"],
            ["second", "project:commonMain"],
            ["implicit"],
            ["container-id"]
        ])
    );
}

#[test]
fn gradle_evaluator_dsl_specific_truth_and_integer_semantics_are_not_approximated() {
    assert_eq!(
        evaluate(
            "record('' ?: 'fallback', 0 || 'yes', ![], true && 'yes')",
            "build.gradle"
        )
        .unwrap(),
        json!([["fallback", true, true, true]])
    );
    assert_eq!(
        evaluate(
            "record(\"\" ?: \"fallback\", -7 / 2, 3 * -2, null?.unknown(effect(\"wrong\")), \"${true}\")",
            "build.gradle.kts"
        )
        .unwrap(),
        json!([["", -3, -6, null, "true"]])
    );
    for (path, script) in [
        ("build.gradle.kts", "val fixed = 1; fixed = 2"),
        ("build.gradle.kts", "if (1) { record(1) }"),
        ("build.gradle", "record(7 / 2)"),
        ("build.gradle.kts", "def wrong = 1"),
        ("build.gradle", "val wrong = 1"),
    ] {
        assert!(evaluate(script, path).is_err(), "{path}: {script}");
    }
}

#[test]
fn gradle_evaluator_compound_assignment_preserves_collection_and_scalar_semantics() {
    let script = r#"
val alias = container.dimensions
container.dimensions += "tier"
container.dimensions += listOf("channel", "region")
record(alias)
var values = listOf(1)
val original = values
values += listOf(2, 3)
values += 4
record(original, values)
var count = 7
count += 3
var text = "prefix"
text += "suffix"
record(count, text, listOf(), listOf(listOf(1), 2))
effect("container-id").dimensions += effect("last")
record(alias)
"#;
    assert_eq!(
        evaluate(script, "build.gradle.kts").unwrap(),
        json!([
            [["tier", "channel", "region", "last"]],
            [[1], [1, 2, 3, 4]],
            [10, "prefixsuffix", [], [[1], 2]],
            "container-id",
            "last",
            [["tier", "channel", "region", "last"]]
        ])
    );
}
