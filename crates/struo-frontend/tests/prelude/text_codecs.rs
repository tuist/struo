use super::*;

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
    let result = eval_prelude_source_to_repr(format!(
        "result = repr(len(yaml_decode({})['copies']))",
        serde_json::to_string(&source).unwrap()
    ));
    assert!(result.is_err(), "YAML alias expansion exceeded its budget");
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
        "content_digest(\"0\", \"sha256\", input_encoding = \"hex\")",
        "content_digest(\"gg\", \"sha256\", input_encoding = \"hex\")",
        "url_normalize(\"../relative/repository\")",
        "url_normalize(\"https://[broken\")",
        "url_normalize(\"https://example.invalid:99999/repo\")",
    ] {
        let error = eval_prelude_source_to_repr(format!("result = {expression}")).unwrap_err();
        assert!(!error.contains("not found"), "{error}");
    }
}
