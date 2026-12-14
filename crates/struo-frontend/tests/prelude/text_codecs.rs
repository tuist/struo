use super::*;

#[test]
fn json_comments_preserve_strings_and_compose_with_metadata_and_errors() {
    let document = r#"/* header */ {
        "text": "https://example.test/*literal*/ // café \\\"quoted\\\"",
        "items": [3, /* middle */ 8, // next
        ], "z": 1, /* repeated */ "z": 4,
    } // final"#;
    let expected: serde_json::Value = serde_json::from_str(
        r#"{"text":"https://example.test/*literal*/ // café \\\"quoted\\\"","items":[3,8],"z":4}"#,
    )
    .unwrap();
    let source = format!(
        r#"
def check():
    decoded = json_decode({document}, comments = True, trailing_commas = True, capture_errors = True, report_duplicates = True, report_order = True)
    if decoded["value"] != json_decode({expected}) or decoded["error"] != None:
        fail(repr(decoded))
    if decoded["duplicates"] != [{{"path": [], "key": "z", "previous": 1, "value": 4}}] or decoded["object_keys"][""] != ["text", "items", "z", "z"]:
        fail(repr(decoded))
    return "ok"
result = check()
"#,
        document = serde_json::to_string(document).unwrap(),
        expected = serde_json::to_string(&expected.to_string()).unwrap(),
    );
    assert_eq!(eval_prelude_source_to_repr(source).unwrap(), "ok");
    for document in [
        "/* unterminated private-comment",
        "{\"x\":1} /* unterminated",
        "[1/* not a separator */2]",
        "[/* missing value */,]",
        "[1,/* trailing comma disabled */]",
    ] {
        let source = serde_json::to_string(document).unwrap();
        assert!(eval_prelude_source_to_repr(format!(
            "result = repr(json_decode({source}, comments = True))"
        ))
        .is_err());
        let result = eval_prelude_source_to_repr(format!(
            r#"parsed = json_decode({source}, comments = True, capture_errors = True, report_duplicates = True, report_order = True)
result = repr([parsed["value"], bool(parsed["error"]), parsed["duplicates"], parsed["object_keys"]])"#
        ))
        .unwrap();
        assert_eq!(result, "[None, True, [], {}]");
    }
    assert!(eval_prelude_source_to_repr(
        "result = repr(json_decode('/* disabled */ null'))".into()
    )
    .is_err());
    assert_eq!(
        eval_prelude_source_to_repr(
            "result = repr(json_decode('// line\\r\\nnull /* café */', comments = True))".into()
        )
        .unwrap(),
        "None"
    );
    assert_eq!(
        eval_prelude_source_to_repr(
            "result = repr(json_decode('null /*' + 'é' * ((16 * 1024 * 1024 - 10) // 2) + ' */', comments = True, capture_errors = True) == {\"value\": None, \"error\": None})".into()
        )
        .unwrap(),
        "True"
    );
    for capture in ["True", "False"] {
        let error = eval_prelude_source_to_repr(format!(
            "result = repr(json_decode('null /*' + 'é' * (8 * 1024 * 1024) + '*/', comments = True, capture_errors = {capture}))"
        ))
        .unwrap_err();
        assert!(error.contains("JSON source exceeds 16 MiB"), "{error}");
    }
}

#[test]
fn json_order_limits_charge_escaped_pointer_paths_before_copying() {
    for capture in ["True", "False"] {
        let source = format!(
            r#"
key = "~" * (1024 * 1024)
source = '{{"' + key + '":[' + ','.join(['{{}}'] * 10) + ']}}'
result = repr(json_decode(source, report_order = True, capture_errors = {capture}))
"#
        );
        assert!(eval_prelude_source_to_repr(source).is_err());
    }
}

#[test]
fn json_object_order_reports_pointer_paths_and_composes_with_existing_envelopes() {
    let source = r#"
def check():
    parsed = json_decode('{"patches":{"z.patch":1,"a.patch":2},"a/b~c":[{"last":0,"first":1}],"empty":{}}', report_order = True, report_duplicates = True, capture_errors = True)
    expected = {"": ["patches", "a/b~c", "empty"], "/patches": ["z.patch", "a.patch"], "/a~1b~0c/0": ["last", "first"], "/empty": []}
    if parsed["object_keys"] != expected or parsed["duplicates"] != [] or parsed["error"] != None or parsed["value"]["patches"]["a.patch"] != 2:
        fail(repr(parsed))
    repeated = json_decode('{"z":1,"a":2,"z":3}', report_order = True, report_duplicates = True)
    if repeated["object_keys"][""] != ["z", "a", "z"] or len(repeated["duplicates"]) != 1 or repeated["value"]["z"] != 3:
        fail(repr(repeated))
    invalid = json_decode('{"z":', report_order = True, capture_errors = True)
    if invalid["value"] != None or invalid["object_keys"] != {} or not invalid["error"]:
        fail(repr(invalid))
    if json_decode('null', report_order = True) != {"value": None, "object_keys": {}}:
        fail("null order")
    return "ok"
result = check()
"#;
    assert_eq!(eval_prelude_source_to_repr(source.into()).unwrap(), "ok");
    for expression in [
        "' ' * (16 * 1024 * 1024 + 1)",
        "'[' + ','.join(['{}'] * 32769) + ']' ",
    ] {
        assert!(eval_prelude_source_to_repr(format!(
            "result = repr(json_decode({expression}, report_order = True, capture_errors = True))"
        ))
        .is_err());
    }
}

#[test]
fn toml_decode_captures_invalid_candidates_without_hiding_source_limits() {
    let source = r#"
def check():
    expected = {"package": {"name": "alpha", "version": "0.2.3"}}
    document = '[package]\nname = "alpha"\nversion = "0.2.3"'
    if toml_decode(document) != expected or toml_decode(document, capture_errors = True) != {"value": expected, "error": None}:
        fail("valid TOML changed")
    bad = toml_decode('[package\nname = "alpha"', capture_errors = True)
    if bad["value"] != None or not bad["error"]:
        fail(repr(bad))
    return "ok"
result = check()
"#;
    assert_eq!(eval_prelude_source_to_repr(source.into()).unwrap(), "ok");
    assert!(eval_prelude_source_to_repr("result = repr(toml_decode('[package'))".into()).is_err());
    for capture in ["True", "False"] {
        assert!(eval_prelude_source_to_repr(format!(
            "result = repr(toml_decode(' ' * (16 * 1024 * 1024 + 1), capture_errors = {capture}))"
        ))
        .is_err());
    }
}

#[test]
fn hcl_decode_limits_utf8_bytes_before_parsing() {
    const LIMIT: usize = 16 * 1024 * 1024;
    for (prefix, expected) in [
        ("answer = 42\n# ascii", "{\"answer\": 42}"),
        ("answer = 42\n# café", "{\"answer\": 42}"),
        ("answer = ?\n# ascii", "None"),
        ("answer = ?\n# café", "None"),
    ] {
        let decode = |bytes| {
            let padding = bytes - prefix.len();
            eval_prelude_source_to_repr(format!(
                "result = repr(hcl_decode({prefix:?} + ' ' * {padding}))"
            ))
        };
        assert_eq!(decode(LIMIT).as_deref(), Ok(expected), "{prefix:?}");
        let error = decode(LIMIT + 1).unwrap_err();
        assert!(error.contains("HCL source exceeds 16 MiB"), "{error}");
    }
}

#[test]
fn unicode_identifier_properties_distinguish_start_and_continuation() {
    let source = r#"
def check():
    for text, start, continuation in [("é", True, True), ("中", True, True), ("_", False, True), ("4", False, True), ("\u0301", False, True), ("💥", False, False)]:
        if unicode_is_xid(text) != start or unicode_is_xid(text, position = "continue") != continuation:
            fail(repr(text))
    return "ok"
result = check()
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
    for expression in [
        "unicode_is_xid('')",
        "unicode_is_xid('ab')",
        "unicode_is_xid('a', position = 'other')",
    ] {
        assert!(eval_prelude_source_to_repr(format!("result = {expression}")).is_err());
    }
}

#[test]
fn json_duplicate_metadata_preserves_paths_and_last_wins_values() {
    let source = r#"
def check():
    parsed = json_decode('{"x": [{"a/b": 1, "a/b": 2}], "features": {"f": 3, "f": 4}, "x": 7}', report_duplicates = True)
    if parsed != {"value": {"x": 7, "features": {"f": 4}}, "duplicates": [{"path": ["x", 0], "key": "a/b", "previous": 1, "value": 2}, {"path": ["features"], "key": "f", "previous": 3, "value": 4}, {"path": [], "key": "x", "previous": [{"a/b": 2}], "value": 7}]}:
        fail(repr(parsed))
    overwritten = json_decode('{"m":{"x":false,"x":[],"x":["next"]}}', report_duplicates = True)
    if [(d["previous"], d["value"]) for d in overwritten["duplicates"]] != [(False, []), ([], ["next"])]:
        fail(repr(overwritten))
    if json_decode('null', report_duplicates = True, capture_errors = True) != {"value": None, "error": None, "duplicates": []}:
        fail("null envelope")
    bad = json_decode('{"a": 1, "a":', report_duplicates = True, capture_errors = True)
    if bad["value"] != None or not bad["error"] or bad["duplicates"] != []:
        fail(repr(bad))
    if json_decode('{"a": 1, "a": 2}') != {"a": 2}:
        fail("default contract changed")
    return "ok"
result = check()
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn duplicate_reporting_handles_long_ancestor_keys_without_duplicating_them_per_element() {
    let source = r#"
key = "k" * (1024 * 1024)
source = '{"' + key + '":[' + ','.join(['0'] * 100000) + ']}'
decoded = json_decode(source, report_duplicates = True)
result = str(len(decoded["value"][key])) + ":" + str(len(decoded["duplicates"]))
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "100000:0"
    );
}

#[test]
fn duplicate_metadata_limits_fail_without_returning_partial_values() {
    for expression in [
        "' ' * (16 * 1024 * 1024 + 1)",
        "'[0,' + (' ' * (16 * 1024 * 1024 - 3)) + ']'",
        r#"'{' + ','.join(['"x":"' + ('a' * (1024 * 1024)) + '"'] * 10) + '}'"#,
        r#"'{' + ','.join(['"x":0'] * 32770) + '}'"#,
        r#"'{"' + ('k' * 1024) + '":{' + ','.join(['"x":0'] * 20000) + '}}'"#,
    ] {
        for capture in ["True", "False"] {
            let source = format!("result = repr(json_decode({expression}, trailing_commas = True, report_duplicates = True, capture_errors = {capture}))");
            assert!(
                eval_prelude_source_to_repr(source).is_err(),
                "captured a resource limit for {expression}"
            );
        }
    }
    assert_eq!(eval_prelude_source_to_repr("result = repr(json_decode('[0,' + (' ' * (16 * 1024 * 1024 - 4)) + ']', trailing_commas = True, report_duplicates = True)[\"value\"])".into()).unwrap(), "[0]");
}

#[test]
fn json_decode_can_capture_parse_errors_without_conflating_null() {
    let source = r#"
def assert_eq(actual, expected):
    if actual != expected:
        fail(repr(actual) + " != " + repr(expected))
assert_eq(json_decode("null", capture_errors = True), {"value": None, "error": None})
assert_eq(json_decode('{"x": [2, 3,],}', trailing_commas = True, capture_errors = True), {"value": {"x": [2, 3]}, "error": None})
bad = json_decode('{"x":', capture_errors = True)
assert_eq(bad["value"], None)
assert_eq(bool(bad["error"]), True)
assert_eq(json_decode('[1, 2]'), [1, 2])
result = "ok"
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn yaml_root_entries_preserve_source_order_and_existing_error_contracts() {
    let source = r#"
def check():
    src = 'z: {nested: [3, false]}\na: &shared {value: yes}\n2: *shared\n'
    expected = [['z', {'nested': [3, False]}], ['a', {'value': 'yes'}], ['2', {'value': 'yes'}]]
    if yaml_decode(src, mapping_entries = True) != expected:
        fail('root mapping order or nested values changed')
    if yaml_decode(src) != {entry[0]: entry[1] for entry in expected}:
        fail('default mapping changed')
    if yaml_decode('{}', mapping_entries = True, capture_errors = True) != {'value': [], 'error': None}:
        fail('empty mapping or success envelope changed')
    if yaml_decode('a: 7\nz: 2', mapping_entries = True) != [['a', 7], ['z', 2]]:
        fail('order was reversed')
    for src in ['[1, 2]', 'null', 'private-invalid: [', '1: first\n"1": second', 'nested: {true: one, "true": two}']:
        result = yaml_decode(src, mapping_entries = True, capture_errors = True)
        if result != {'value': None, 'error': 'could not decode YAML'}:
            fail('error envelope changed or source leaked')
    return 'ok'
result = check()
"#;
    assert_eq!(eval_prelude_source_to_repr(source.into()).unwrap(), "ok");
    assert!(eval_prelude_source_to_repr(
        "result = yaml_decode('[1, 2]', mapping_entries = True)".into()
    )
    .is_err());
}

#[test]
fn data_codecs_reject_missing_json_values_and_colliding_yaml_keys() {
    for expression in [
        "json_decode('[,]', trailing_commas = True)",
        "json_decode('{,}', trailing_commas = True)",
        r#"yaml_decode('1: first\n"1": second\n')"#,
        r#"yaml_decode('true: first\n"true": second\n')"#,
        r#"yaml_decode('null: first\n"null": second\n')"#,
        r#"yaml_decode('nested: {1: first, "1": second}')"#,
    ] {
        assert!(
            eval_prelude_source_to_repr(format!("result = repr({expression})")).is_err(),
            "{expression}"
        );
    }
}

#[test]
fn yaml_decode_bounds_alias_expansion_and_preserves_small_aliases() {
    let small = "items: &items [1, 2]\ncopies: [*items, *items]\n";
    assert_eq!(
        eval_prelude_source_to_repr(format!(
            "result = repr(yaml_decode({})['copies'])",
            serde_json::to_string(small).unwrap()
        ))
        .unwrap(),
        "[[1, 2], [1, 2]]"
    );
    let source = format!(
        "items: &items [{}]\ncopies: [{}]\n",
        vec!["0"; 1024].join(","),
        vec!["*items"; 1024].join(",")
    );
    for mapping_entries in ["False", "True"] {
        let result = eval_prelude_source_to_repr(format!(
            "result = repr(yaml_decode({}, mapping_entries = {mapping_entries}))",
            serde_json::to_string(&source).unwrap()
        ));
        assert!(result.is_err(), "YAML alias expansion exceeded its budget");
    }
}

#[test]
fn url_normalize_can_capture_invalid_release_urls() {
    let source = r#"
def check():
    valid = url_normalize("https://EXAMPLE.invalid:443/a/../repo", capture_errors = True)
    if valid != {"value": "https://example.invalid/repo", "error": None}:
        fail(repr(valid))
    for source in ["https://[broken", "../relative/repository"]:
        invalid = url_normalize(source, capture_errors = True)
        if invalid["value"] != None or not invalid["error"]:
            fail(repr(invalid))
    return "ok"
result = check()
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn url_normalization_preserves_components_and_uses_standard_serialization() {
    let source = r#"
def assert_eq(actual, expected):
    if actual != expected:
        fail(repr(actual) + " != " + repr(expected))
assert_eq(url_normalize("https://EXAMPLE.invalid:443/a/../repo"), "https://example.invalid/repo")
assert_eq(url_normalize("https://EXAMPLE.invalid:8443/a%2Fb?x=a+b&x=%2F#tag"), "https://example.invalid:8443/a%2Fb?x=a+b&x=%2F#tag")
assert_eq(url_normalize("https://example.invalid/a/%2e%2e/repo"), "https://example.invalid/repo")
assert_eq(url_normalize("file:///a/../source%20dir"), "file:///source%20dir")
assert_eq(url_normalize("ssh://git@EXAMPLE.invalid:22/repo"), "ssh://git@EXAMPLE.invalid:22/repo")
result = "ok"
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn text_codecs_preserve_url_and_unicode_semantics() {
    let source = r#"
def assert_eq(actual, expected):
    if actual != expected:
        fail(repr(actual) + " != " + repr(expected))
decoded = percent_decode("feature%2Fx+%C3%A9%252F")
assert_eq(decoded, "feature/x+é%2F")
assert_eq(percent_decode("bad%2Z%"), "bad%2Z%")
assert_eq(form_urlencode([["key", "*-._+20%30 Z/z#foo=bar&zap[]?to\\()'\""]]), "key=*-._%2B20%2530+Z%2Fz%23foo%3Dbar%26zap%5B%5D%3Fto%5C%28%29%27%22")
assert_eq(form_urlencode([["é", "a b"], ["é", "+"], ["", ""]]), "%C3%A9=a+b&%C3%A9=%2B&=")
assert_eq(form_urldecode("%C3%A9=a+b&%C3%A9=%2B&=&bare&&x=a=b"), [["é", "a b"], ["é", "+"], ["", ""], ["bare", ""], ["x", "a=b"]])
assert_eq(form_urldecode("x=bad%2Z%"), [["x", "bad%2Z%"]])
assert_eq(form_urldecode("unused=%FF&branch=main", lossy = True), [["unused", "�"], ["branch", "main"]])
assert_eq(form_urlencode(form_urldecode("branch=%FF", lossy = True)), "branch=%EF%BF%BD")
assert_eq(form_urldecode("%C3=x%FF+y&z=bad%2Z%", lossy = True), [["�", "x� y"], ["z", "bad%2Z%"]])
assert_eq(form_urlencode([]), "")
assert_eq(form_urldecode(""), [])
assert_eq(unicode_normalize("e\u0301"), "é")
assert_eq(unicode_normalize("é", form = "NFD"), "e\u0301")
assert_eq(unicode_normalize("①", form = "NFC"), "①")
assert_eq(unicode_normalize("①", form = "NFKC"), "1")
assert_eq(content_digest("abc", "sha1"), "a9993e364706816aba3e25717850c26c9cd0d89d")
assert_eq(content_digest("abc", "sha256"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
assert_eq(content_digest("abc", "sha384"), "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7")
assert_eq(content_digest("abc", "sha512"), "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f")
assert_eq(content_digest("abc", "blake3"), "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85")
assert_eq(content_digest("abc", "sha256", input_encoding = "utf16le"), "13e228567e8249fce53337f25d7970de3bd68ab2653424c7b8f9fd05e33caedf")
assert_eq(content_digest("é😀", "sha256", input_encoding = "utf16le"), "9bc8204c46d066bb5319ef802e4a5fe38bae0e7861e5909b33cd865dad8b4f5f")
assert_eq(content_digest("00ff807f", "sha256", input_encoding = "hex"), "049426b578cc61154a0dffb6e0fe305e12ac496d6e36e0d833d55fffc363fa51")
assert_eq(content_digest("616263", "sha256", input_encoding = "hex"), content_digest("abc", "sha256"))
assert_eq(content_digest("abc", "sha256", output_encoding = "base64"), "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=")
assert_eq(content_digest("abc", "sha1", output_encoding = "base64"), "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=")
assert_eq(content_digest("00ff807f", "sha256", input_encoding = "hex", output_encoding = "base64"), "BJQmtXjMYRVKDf+24P4wXhKsSW1uNuDYM9Vf/8Nj+lE=")
assert_eq(content_digest("", "xxh3_64", output_encoding = "decimal"), "3244421341483603138")
assert_eq(content_digest(",", "xxh3_64", output_encoding = "decimal"), "3660690302424466814")
assert_eq(content_digest("foo,bar", "xxh3_64", output_encoding = "decimal"), "10292076446133652019")
assert_eq(content_digest("foo,,bar", "xxh3_64", output_encoding = "decimal"), "17231529310499303170")
assert_eq(content_digest("naïve,東京,😀", "xxh3_64", output_encoding = "decimal"), "11781586963312510089")
assert_eq(content_digest("a,b,c", "xxh3_64", output_encoding = "decimal"), "380853340397997038")
assert_eq(content_digest("a" * 241, "xxh3_64", output_encoding = "decimal"), "17784696633448601904")
assert_eq(content_digest("prefix," + "абв😀" * 70 + ",suffix", "xxh3_64", output_encoding = "decimal"), "5038609428629297667")
assert_eq(content_digest("naïve,東京,😀", "xxh3_64"), "a3809aebee9d8489")
assert_eq(content_digest("naïve,東京,😀", "xxh3_64", output_encoding = "base64"), "o4Ca6+6dhIk=")
assert_eq(content_digest("6e61c3af76652ce69db1e4baac2cf09f9880", "xxh3_64", input_encoding = "hex", output_encoding = "decimal"), "11781586963312510089")
result = "ok"
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn text_codecs_reject_invalid_utf8_and_unknown_algorithms() {
    for expression in [
        "percent_decode(\"%FF\")",
        "form_urldecode(\"key=%FF\")",
        "form_urldecode(\"%C3=x\")",
        "form_urlencode([[\"a\", 1]])",
        "form_urlencode([[\"a\", \"b\", \"c\"]])",
        "unicode_normalize(\"x\", form = \"unknown\")",
        "content_digest(\"abc\", \"md5\")",
        "content_digest(\"x\", \"sha256\", input_encoding = \"unknown\")",
        "content_digest(\"abc\", \"sha256\", output_encoding = \"unknown\")",
        "content_digest(\"abc\", \"sha256\", output_encoding = \"decimal\")",
        "content_digest(\"abc\", \"xxh3_64\", output_encoding = \"unknown\")",
        "content_digest(\"0\", \"sha256\", input_encoding = \"hex\")",
        "content_digest(\"gg\", \"sha256\", input_encoding = \"hex\")",
        "url_normalize(\"../relative/repository\")",
        "url_normalize(\"https://[broken\")",
        "url_normalize(\"https://example.invalid:99999/repo\")",
        "select_lines(\"a\", max_lines = -1)",
        "select_lines(\"a\", max_line_chars = -1)",
        "select_lines(\"a\", needles = 42)",
        "select_lines(\"a\", needles = [1])",
        "select_lines(\"a\", key = \"body\")",
        "select_lines({\"a\": 1}, key = \"a\")",
    ] {
        let error = eval_prelude_source_to_repr(format!("result = {expression}")).unwrap_err();
        assert!(!error.contains("not found"), "{error}");
    }
    let missing_key = eval_prelude_source_to_repr(
        "result = select_lines({\"a\": \"x\"}, key = \"missing\")".to_string(),
    )
    .unwrap_err();
    assert!(
        missing_key.contains("select_lines key `missing` not found"),
        "{missing_key}"
    );
}

#[test]
fn select_lines_filters_lines_and_enforces_limits_across_full_input() {
    let source = r#"
def assert_eq(actual, expected):
    if actual != expected:
        fail("expected " + repr(expected) + ", got " + repr(actual))

sample = "alpha\n  \nbeta\ngamma\n"
assert_eq(
    select_lines(sample),
    {"lines": ["alpha", "beta", "gamma"], "total_lines": 4, "exceeded_lines": False, "exceeded_line_chars": False},
)
assert_eq(
    select_lines(sample, needles = ["alp", "gam"]),
    {"lines": ["alpha", "gamma"], "total_lines": 4, "exceeded_lines": False, "exceeded_line_chars": False},
)
assert_eq(
    select_lines(sample, needles = []),
    {"lines": [], "total_lines": 4, "exceeded_lines": False, "exceeded_line_chars": False},
)
assert_eq(
    select_lines(sample, max_lines = 4),
    {"lines": ["alpha", "beta", "gamma"], "total_lines": 4, "exceeded_lines": False, "exceeded_line_chars": False},
)
assert_eq(
    select_lines(sample, max_lines = 3)["exceeded_lines"],
    True,
)
# Line-count limit takes precedence over per-line character limit even when an
# earlier line exceeds max_line_chars; matched lines are cleared when a limit trips.
both = select_lines("toolong\na\nb\nc\n", needles = ["b"], max_lines = 3, max_line_chars = 3)
assert_eq(both["exceeded_lines"], True)
assert_eq(both["exceeded_line_chars"], True)
assert_eq(both["lines"], [])
# Unmatched lines are still checked against max_line_chars using Unicode scalar count.
assert_eq(
    select_lines("😀😀😀\nmatch\n", needles = ["match"], max_line_chars = 5),
    {"lines": ["match"], "total_lines": 2, "exceeded_lines": False, "exceeded_line_chars": False},
)
long_only = select_lines("match\nunmatched_long_line\n", needles = ["match"], max_line_chars = 5)
assert_eq(long_only["exceeded_line_chars"], True)
assert_eq(long_only["lines"], [])
assert_eq(
    select_lines({"body": sample, "other": "ignored"}, key = "body", needles = ["bet"]),
    {"lines": ["beta"], "total_lines": 4, "exceeded_lines": False, "exceeded_line_chars": False},
)
result = "ok"
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
}

#[test]
fn freeze_returns_immutable_native_starlark_values_and_rejects_cycles() {
    let source = r#"
def assert_eq(actual, expected):
    if actual != expected:
        fail("expected " + repr(expected) + ", got " + repr(actual))

shared = {"nums": [1, 2], "pair": ("a", 3), "flag": True, "empty": None}
frozen = freeze({"left": shared, "right": shared, "big": 5000000000})
shared["nums"].append(99)
assert_eq(type(frozen), "dict")
assert_eq(type(frozen["left"]), "dict")
assert_eq(type(frozen["left"]["nums"]), "list")
assert_eq(type(frozen["left"]["pair"]), "tuple")
assert_eq(frozen["left"]["nums"], [1, 2])
assert_eq(frozen["right"]["nums"], [1, 2])
assert_eq(frozen["big"], 5000000000)
# Standard dict operations work symmetrically on frozen dicts.
assert_eq(dict(frozen)["big"], 5000000000)
assert_eq({"left": {"nums": [1, 2], "pair": ("a", 3), "flag": True, "empty": None}, "right": {"nums": [1, 2], "pair": ("a", 3), "flag": True, "empty": None}, "big": 5000000000} == frozen, True)
plain = {"extra": 1}
plain.update(frozen)
assert_eq(plain["big"], 5000000000)
assert_eq(({"extra": 1} | frozen)["big"], 5000000000)
assert_eq(json_encode(frozen["left"]["nums"]), "[1,2]")
# Deep shared DAG freezes without exponential blowup.
def _make_dag():
    node = [1]
    for _ in range(40):
        node = [node, node]
    return node
frozen_dag = freeze(_make_dag())
assert_eq(len(frozen_dag), 2)
result = "ok"
"#;
    assert_eq!(
        eval_prelude_source_to_repr(source.to_string()).unwrap(),
        "ok"
    );
    let cycle_err = eval_prelude_source_to_repr(
        "d = {}\nd[\"self\"] = d\nresult = repr(freeze(d))".to_string(),
    )
    .unwrap_err();
    assert!(
        cycle_err.contains("cannot freeze cyclic value"),
        "{cycle_err}"
    );
    let mutate_err = eval_prelude_source_to_repr(
        "d = freeze({\"a\": [1]})\nd[\"a\"].append(2)\nresult = \"bad\"".to_string(),
    )
    .unwrap_err();
    assert!(
        mutate_err.to_ascii_lowercase().contains("immutable"),
        "{mutate_err}"
    );
}
