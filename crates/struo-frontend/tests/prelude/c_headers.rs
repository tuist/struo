use super::*;

fn c_library_source(attrs: &str) -> String {
    format!(
        r#"{prelude}
def host_os():
    return "linux"

def host_which(name):
    return "/tools/" + name

def host_command(argv, env = None, merge_stderr = None):
    return "tool test\n"

ctx = {{
    "label": {{"package": "pkg", "name": "answer", "id": "pkg/answer"}},
    "attr": {attrs},
    "deps": [],
    "srcs": ["src/*.c"],
    "build_dir": ".struo/out/pkg/answer",
    "scratch_dir": ".struo/tmp/analysis/pkg/answer",
    "capability": "build",
}}
result = repr(_c_library_impl(ctx))
"#,
        prelude = all_prelude_source(),
    )
}

fn c_library_workspace() -> TempDir {
    let workspace = TempDir::new().unwrap();
    let root = workspace.path();
    for (path, contents) in [
        ("pkg/src/answer.c", "#include \"answer/answer.h\"\n"),
        ("pkg/public/answer.h", "int answer(void);\n"),
    ] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), contents).unwrap();
    }
    workspace
}

#[test]
fn c_library_stages_public_headers_under_include_prefix() {
    let workspace = c_library_workspace();
    let source = c_library_source(
        r#"{"hdrs": ["public/answer.h"], "strip_include_prefix": "public", "include_prefix": "answer"}"#,
    );
    let (store, result) = with_active_store(
        AnalysisStore::new(
            workspace.path().to_path_buf(),
            "pkg".to_string(),
            ".struo/out/pkg/answer".to_string(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    let provider = result.unwrap();
    let staged = ".struo/out/pkg/answer/_virtual_includes/answer/answer.h";
    let copy = action_by_identifier(&store, "pkg/answer:c-virtual-include:answer/answer.h");
    match &copy.operation {
        Some(DeclaredActionOperation::CopyPath {
            sources,
            destination,
            ..
        }) => {
            assert_eq!(sources, &vec!["pkg/public/answer.h".to_string()]);
            assert_eq!(destination, staged);
        }
        other => panic!("expected a copy action, got {other:?}"),
    }
    assert!(
        provider.contains("\"include_dirs\": [\".struo/out/pkg/answer/_virtual_includes\"]"),
        "{provider}"
    );
    assert!(provider.contains(staged), "{provider}");

    let compile = action_by_identifier(&store, "pkg/answer:c-compile:pkg/src/answer.c");
    let argv = compile.argv.to_vec();
    assert!(argv
        .windows(2)
        .any(|pair| pair == ["-I", ".struo/out/pkg/answer/_virtual_includes"]));
    assert!(
        !argv.iter().any(|arg| arg == "-iquote" || arg == "."),
        "{argv:?}"
    );
    assert!(!argv.iter().any(|arg| arg == "pkg/public"), "{argv:?}");
    assert!(compile.inputs.contains(&staged.to_string()));
}

#[test]
fn c_library_without_prefixes_stages_headers_at_their_workspace_paths_after_their_directories() {
    let workspace = c_library_workspace();
    let source = c_library_source(r#"{"hdrs": ["public/answer.h"]}"#);
    let (store, result) = with_active_store(
        AnalysisStore::new(
            workspace.path().to_path_buf(),
            "pkg".to_string(),
            ".struo/out/pkg/answer".to_string(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    let provider = result.unwrap();
    let root = ".struo/out/pkg/answer/_virtual_includes";
    let staged = ".struo/out/pkg/answer/_virtual_includes/pkg/public/answer.h";
    assert!(
        provider.contains(&format!("\"include_dirs\": [\"pkg/public\", \"{root}\"]")),
        "{provider}"
    );
    let copy = action_by_identifier(&store, "pkg/answer:c-virtual-include:pkg/public/answer.h");
    match &copy.operation {
        Some(DeclaredActionOperation::CopyPath { destination, .. }) => {
            assert_eq!(destination, staged);
        }
        other => panic!("expected a copy action, got {other:?}"),
    }
    let compile = action_by_identifier(&store, "pkg/answer:c-compile:pkg/src/answer.c");
    let argv = compile.argv.to_vec();
    let position = |dir: &str| argv.windows(2).position(|pair| pair == ["-I", dir]);
    assert!(
        position("pkg/public").unwrap() < position(root).unwrap(),
        "{argv:?}"
    );
    assert!(!argv.iter().any(|arg| arg == "-iquote"), "{argv:?}");
    assert!(compile.inputs.contains(&staged.to_string()));
}

#[test]
fn c_library_rejects_headers_outside_strip_include_prefix() {
    let workspace = c_library_workspace();
    let source =
        c_library_source(r#"{"hdrs": ["public/answer.h"], "strip_include_prefix": "include"}"#);
    let (_, result) = with_active_store(
        AnalysisStore::new(
            workspace.path().to_path_buf(),
            "pkg".to_string(),
            ".struo/out/pkg/answer".to_string(),
        ),
        || eval_prelude_source_to_repr(source),
    );
    let error = result.unwrap_err();
    assert!(
        error.contains("c_header_outside_strip_include_prefix"),
        "{error}"
    );
    assert!(error.contains("strip_include_prefix"), "{error}");
}
