use serde_json::{json, Value};

use super::*;

fn eval(body: &str) -> Result<Value, String> {
    let source = format!(
        "{}\n{}\n{body}\n",
        include_str!("../../prelude/common.star"),
        include_str!("../../prelude/github_expressions.star"),
    );
    eval_prelude_source_to_repr(source).map(|text| serde_json::from_str(&text).unwrap())
}

const ENV: &str = r#"
def env(status):
    return {"contexts": {
        "github": {"ref": "refs/heads/main", "event": {"labels": [{"name": "Bug"}, {"name": "ci"}, {}]}},
        "matrix": {"os": "linux", "count": 3},
        "steps": {"a-b": {"outputs": {"ok": "false"}}},
        "secrets": {},
    }, "status": status, "hashes": {}, "pending": []}
"#;

#[test]
fn github_expressions_follow_the_documented_rules() {
    let cases = [
        // Precedence, and operands as results.
        ("true || false && false", json!(true)),
        ("!true || true", json!(true)),
        ("(true || true) && false", json!(false)),
        ("1 < 2 == true", json!(true)),
        ("matrix.os == 'mac' && 'a' || 'b'", json!("b")),
        ("'' || 'fallback'", json!("fallback")),
        // Loose comparison.
        ("'ABC' == 'abc'", json!(true)),
        ("null == 0", json!(true)),
        ("'' == 0", json!(true)),
        ("true == '1'", json!(true)),
        ("true == 'true'", json!(false)),
        ("'0x10' == 16", json!(true)),
        ("NaN == NaN", json!(false)),
        ("NaN != NaN", json!(true)),
        ("NaN || 'nothing'", json!("nothing")),
        ("'NaN' || 'nothing'", json!("NaN")),
        ("'10' > 9", json!(true)),
        ("'b' > 'A'", json!(true)),
        // Strings are true, even this one.
        ("steps.a-b.outputs.ok && 'set'", json!("set")),
        // Property access.
        ("github['ref']", json!("refs/heads/main")),
        ("GitHub.REF", json!("refs/heads/main")),
        ("github.missing.deeper", json!(null)),
        ("github.event.labels[1].name", json!("ci")),
        ("github.event.labels.*.name", json!(["Bug", "ci"])),
        ("secrets.NOT_SET", json!(null)),
        // Functions.
        ("contains(github.event.labels.*.name, 'bug')", json!(true)),
        ("contains('Hello', 'ELL')", json!(true)),
        ("startsWith(github.ref, 'refs/heads/')", json!(true)),
        ("endsWith('v1.2', '.1')", json!(false)),
        ("format('{1}-{0} {{x}}', 'a', 2)", json!("2-a {x}")),
        ("format('it''s')", json!("it's")),
        ("join(github.event.labels.*.name, '+')", json!("Bug+ci")),
        ("fromJSON('[1, {\"a\": 2}]')[1].a", json!(2)),
        (
            "toJSON(matrix)",
            json!("{\n  \"os\": \"linux\",\n  \"count\": 3\n}"),
        ),
        ("toJSON(fromJSON('[]'))", json!("[]")),
    ];
    let expressions = cases.iter().map(|(text, _)| text).collect::<Vec<_>>();
    let found = eval(&format!(
        "{ENV}\nresult = _json_encode([_github_evaluate(text, env(\"success\")) for text in {}])",
        serde_json::to_string(&expressions).unwrap()
    ))
    .unwrap();
    for ((text, expected), found) in cases.iter().zip(found.as_array().unwrap()) {
        assert_eq!(found, expected, "{text}");
    }
}

#[test]
fn github_templates_keep_the_type_of_a_lone_expression() {
    let found = eval(&format!(
        r#"{ENV}
result = _json_encode([_github_interpolate_tree(value, env("success")) for value in [
    "${{{{ matrix.count }}}}",
    "n=${{{{ matrix.count }}}}, ${{{{ '}}}}' }}}}",
    {{"a": ["${{{{ matrix.os }}}}", 1], "${{{{ matrix.os }}}}": None}},
    "${{{{ fromJSON('[true]') }}}}",
]])"#
    ))
    .unwrap();
    assert_eq!(
        found,
        json!([3, "n=3, }}", {"a": ["linux", 1], "linux": null}, [true]])
    );
}

#[test]
fn github_conditions_need_success_unless_they_check_the_status() {
    // Whether each condition holds after success, and after failure.
    let cases = [
        ("None", [true, false]),
        ("True", [true, false]),
        ("False", [false, false]),
        ("\"always()\"", [true, true]),
        ("\"failure()\"", [false, true]),
        ("\"${{ !cancelled() }}\"", [true, true]),
        ("\"matrix.os == 'linux'\"", [true, false]),
        ("\"matrix.os == 'linux' && always()\"", [true, true]),
        // Naming a function in a string does not check the status.
        ("\"contains('always()', 'a')\"", [true, false]),
        // Text around an expression makes a string, which is true.
        ("\"${{ false }} \"", [true, false]),
    ];
    for (condition, expected) in cases {
        let found = eval(&format!(
            "{ENV}\nresult = _json_encode([_github_condition({condition}, env(status)) for status in [\"success\", \"failure\"]])"
        ))
        .unwrap();
        assert_eq!(found, json!(expected), "{condition}");
    }
}

#[test]
fn github_expressions_report_what_they_cannot_evaluate() {
    let evaluate = |text: &str| {
        eval(&format!(
            "{ENV}\nresult = _json_encode(_github_evaluate({}, env(\"success\")))",
            serde_json::to_string(text).unwrap()
        ))
    };
    for (text, expected) in [
        (
            "unknown.value",
            "the `unknown` context is not available here",
        ),
        ("launch('x')", "unknown function `launch`"),
        ("fromJSON('{')", "fromJSON"),
        ("'open", "unterminated string"),
        ("(1", "unbalanced"),
        ("a ? b", "unexpected `?`"),
    ] {
        let error = evaluate(text).unwrap_err();
        assert!(error.contains(expected), "{text}: {error}");
    }
    // An operand that is not chosen cannot fail the expression.
    assert_eq!(evaluate("false && unknown.value").unwrap(), json!(false));

    let hashes = eval(&format!(
        "{ENV}\nstate = env(\"success\")\n_github_evaluate(\"hashFiles('a', '**/b')\", state)\nresult = _json_encode(state[\"pending\"])"
    ))
    .unwrap();
    assert_eq!(hashes, json!(["[\"a\",\"**/b\"]"]));
}
