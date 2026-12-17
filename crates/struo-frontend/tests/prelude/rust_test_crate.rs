use super::*;

fn rust_test_crate_source(test_attrs: &str, crate_provider: &str) -> String {
    format!(
        r#"{prelude}
def library(name, attrs, deps, srcs):
    ctx = {{"label": {{"package": "", "name": name, "id": name}}, "attr": attrs, "deps": deps, "deps_by_role": {{}}, "srcs": srcs, "capability": "build"}}
    return _rust_library_impl(ctx)
words = library("words", {{"crate_root": "words/lib.rs"}}, [], ["words/*.rs"])
greet = library("greet", {{"crate_name": "greeting", "crate_root": "greet/lib.rs", "edition": "2018", "features": ["fancy"], "rustc_flags": ["--cfg=library_flag"], "rustc_env": {{"GREETING": "library"}}}}, [words], ["greet/*.rs"])
test_ctx = {{"label": {{"package": "", "name": "greet_test", "id": "greet_test"}}, "attr": {test_attrs}, "deps": [words], "deps_by_role": {{"crate": [{crate_provider}]}}, "srcs": ["extra/*.rs"], "build_dir": ".struo/out/greet_test", "scratch_dir": ".struo/tmp/analysis/greet_test", "capability": "build"}}
def check_record(record):
    if "words" in repr(record.get("attrs")) or sorted(record.keys()) != ["attrs", "build_script", "compile_data_inputs", "crate_root", "data_inputs", "env_file_inputs", "source_inputs", "sources", "staged"]:
        fail("test_crate must not copy dependency providers: " + repr(record.keys()))
check_record(greet["test_crate"])
_rust_test_impl(test_ctx)
result = "ok"
"#,
        prelude = all_prelude_source(),
    )
}

fn rust_test_crate_workspace() -> TempDir {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (path, contents) in [
        ("words/lib.rs", "pub fn word() -> &'static str { \"hi\" }\n"),
        (
            "greet/lib.rs",
            "fn private() -> &'static str { words::word() }\n",
        ),
        ("extra/more.rs", "#[test]\nfn more() {}\n"),
    ] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), contents).unwrap();
    }
    workspace
}

#[test]
fn rust_test_crate_compiles_the_library_crate_with_its_settings_and_deps() {
    let workspace = rust_test_crate_workspace();
    let root = workspace.path();
    let source = rust_test_crate_source(
        r#"{"crate": "./greet", "rustc_flags": ["--cfg=test_flag"], "rustc_env": {"EXTRA": "test"}}"#,
        "greet",
    );
    let (store, result) =
        with_active_store(store_for(root, ""), || eval_prelude_source_to_repr(source));
    result.unwrap();
    let action = action_by_identifier(&store, "greet_test:rustc");
    let rendered = format!("{} {action:?}", action.argv.to_vec().join(" "));
    for expected in [
        "--crate-name greeting",
        "--edition 2018",
        "--test",
        "feature=\\\"fancy\\\"",
        "--cfg=library_flag",
        "--cfg=test_flag",
        "--extern words=",
        "greet/lib.rs",
    ] {
        assert!(
            rendered.contains(expected),
            "missing `{expected}` in {rendered}"
        );
    }
    assert!(
        rendered.find("--cfg=library_flag").unwrap() < rendered.find("--cfg=test_flag").unwrap(),
        "the library's flags come before the test's: {rendered}"
    );
    assert_eq!(
        action.env.get("GREETING").map(String::as_str),
        Some("library")
    );
    assert_eq!(action.env.get("EXTRA").map(String::as_str), Some("test"));
    for input in ["greet/lib.rs", "extra/more.rs"] {
        assert!(
            action.inputs.iter().any(|path| path == input),
            "missing input {input}: {:?}",
            action.inputs
        );
    }
}

#[test]
fn rust_test_crate_rejects_targets_that_are_not_rust_libraries() {
    let workspace = rust_test_crate_workspace();
    let source = rust_test_crate_source(
        r#"{"crate": "./greet"}"#,
        r#"{"label_id": "greet", "crate_name": "greet"}"#,
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let error = result.unwrap_err();
    assert!(error.contains("rust_test_crate_not_library"), "{error}");
}

#[test]
fn rust_test_crate_rejects_an_explicit_crate_root() {
    let workspace = rust_test_crate_workspace();
    let source = rust_test_crate_source(
        r#"{"crate": "./greet", "crate_root": "extra/more.rs"}"#,
        "greet",
    );
    let (_, result) = with_active_store(store_for(workspace.path(), ""), || {
        eval_prelude_source_to_repr(source)
    });
    let error = result.unwrap_err();
    assert!(error.contains("rust_test_crate_root_conflict"), "{error}");
}
