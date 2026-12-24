use super::*;

/// The file chosen for each of `platforms`, or the diagnostic message.
fn select(names: &str, platforms: &str, patterns: &str, known: &str) -> Result<String, String> {
    let words =
        |text: &str| serde_json::to_string(&text.split_whitespace().collect::<Vec<_>>()).unwrap();
    let (names, platforms, known) = (words(names), words(platforms), words(known));
    eval_prelude_source_to_repr(format!(
        "{}\nchosen = _select_release_assets({names}, {platforms}, {patterns}, {known})\nresult = \" \".join([platform + \"=\" + choice[\"name\"] for platform, choice in chosen.items()])",
        all_prelude_source()
    ))
}

const PROTOC: &str = "protobuf-37.1.bazel.tar.gz protobuf-37.1.zip protoc-37.1-linux-aarch_64.zip protoc-37.1-linux-ppcle_64.zip protoc-37.1-linux-x86_32.zip protoc-37.1-linux-x86_64.zip protoc-37.1-osx-aarch_64.zip protoc-37.1-osx-universal_binary.zip protoc-37.1-win32.zip protoc-37.1-win64.zip tool_integrity.bzl";
const BAT: &str = "bat-v0.27.0-aarch64-unknown-linux-gnu.tar.gz bat-v0.27.0-aarch64-unknown-linux-musl.tar.gz bat-v0.27.0-arm-unknown-linux-gnueabihf.tar.gz bat-v0.27.0-i686-pc-windows-msvc.zip bat-v0.27.0-x86_64-apple-darwin.tar.gz bat-v0.27.0-x86_64-pc-windows-gnu.zip bat-v0.27.0-x86_64-pc-windows-msvc.zip bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz bat-v0.27.0-x86_64-unknown-linux-musl.tar.gz bat_0.27.0_amd64.deb";
const JQ: &str = "jq-1.8.2.tar.gz jq-linux-amd64 jq-linux-arm64 jq-linux-armhf jq-linux-i386 jq-linux64 jq-macos-arm64 jq-osx-amd64 jq-win64.exe jq-windows-amd64.exe jq-windows-i386.exe sha256sum.txt";

#[test]
fn a_release_file_is_chosen_by_the_platform_in_its_name() {
    for (names, known, expected) in [
        // `win32` is not a 64-bit build, and `universal_binary` runs on Intel.
        (PROTOC, "protobuf protoc 37 1", "linux-arm64=protoc-37.1-linux-aarch_64.zip linux-x86_64=protoc-37.1-linux-x86_64.zip macos-arm64=protoc-37.1-osx-aarch_64.zip macos-x86_64=protoc-37.1-osx-universal_binary.zip windows-x86_64=protoc-37.1-win64.zip"),
        // glibc and MSVC builds come before musl and MinGW ones, packages for
        // a system's own installer never count, and ARM macOS has no build.
        (BAT, "bat v0 27 0", "linux-arm64=bat-v0.27.0-aarch64-unknown-linux-gnu.tar.gz linux-x86_64=bat-v0.27.0-x86_64-unknown-linux-gnu.tar.gz macos-x86_64=bat-v0.27.0-x86_64-apple-darwin.tar.gz windows-x86_64=bat-v0.27.0-x86_64-pc-windows-msvc.zip"),
        // Plain programs, where an exact architecture beats `linux64`.
        (JQ, "jq 1 8 2", "linux-arm64=jq-linux-arm64 linux-x86_64=jq-linux-amd64 macos-arm64=jq-macos-arm64 macos-x86_64=jq-osx-amd64 windows-x86_64=jq-windows-amd64.exe"),
    ] {
        let chosen = select(
            names,
            "linux-arm64 linux-x86_64 macos-arm64 macos-x86_64 windows-arm64 windows-x86_64",
            "{}",
            known,
        );
        assert_eq!(chosen.unwrap(), expected);
    }
}

#[test]
fn a_file_for_every_system_counts_only_when_no_file_names_one() {
    assert_eq!(
        select(
            "detekt-cli-1.23.8.zip detekt-cli-1.23.8.zip.asc",
            "linux-arm64 windows-x86_64",
            "{}",
            "detekt cli 1 23 8"
        )
        .unwrap(),
        "linux-arm64=detekt-cli-1.23.8.zip windows-x86_64=detekt-cli-1.23.8.zip"
    );
    assert_eq!(
        select(
            "lint-1.0.zip lint-1.0-linux-x86_64.zip",
            "linux-x86_64 macos-arm64",
            "{}",
            "lint 1 0"
        )
        .unwrap(),
        "linux-x86_64=lint-1.0-linux-x86_64.zip"
    );
}

#[test]
fn files_that_differ_in_more_than_the_platform_need_a_pattern() {
    let names = "py-3.13-linux-x86_64-debug.tar.gz py-3.13-linux-x86_64-stripped.tar.gz py-3.14-linux-x86_64-stripped.tar.gz";
    let error = select(names, "linux-x86_64", "{}", "py").unwrap_err();
    assert!(error.contains("several files for linux-x86_64"), "{error}");
    assert_eq!(
        select(
            names,
            "linux-x86_64",
            r#"{"*": "py-3.14-*-stripped.tar.gz"}"#,
            "py"
        )
        .unwrap(),
        "linux-x86_64=py-3.14-linux-x86_64-stripped.tar.gz"
    );
    let error = select(
        names,
        "linux-x86_64",
        r#"{"linux-x86_64": "py-*-stripped.tar.gz"}"#,
        "py",
    )
    .unwrap_err();
    assert!(error.contains("matches 2 files"), "{error}");
}

#[test]
fn an_archive_layout_finds_each_program() {
    let layout = |entries: &str, name: &str, os: &str| {
        eval_prelude_source_to_repr(format!(
            "{}\nlayout = _release_layout({entries}, [{name:?}], {os:?}, [])\nresult = repr(layout)",
            all_prelude_source()
        ))
        .unwrap()
    };
    // A wrapping directory goes, `bin` stays, and a program named after its
    // platform is found when none has the exact name.
    for (entries, name, os, expected) in [
        (
            r#"["gh_2/LICENSE", "gh_2/bin/gh", "gh_2/share/gh"]"#,
            "gh",
            "linux",
            r#"{"strip_components": 1, "executables": ["bin/gh"]}"#,
        ),
        (
            r#"["bin/gh.exe"]"#,
            "gh",
            "windows",
            r#"{"strip_components": 0, "executables": ["bin/gh.exe"]}"#,
        ),
        (
            r#"["yq_linux_amd64", "install-man-page.sh"]"#,
            "yq",
            "linux",
            r#"{"strip_components": 0, "executables": ["yq_linux_amd64"]}"#,
        ),
        (
            r#"["README.md"]"#,
            "yq",
            "linux",
            r#"{"missing": "yq", "paths": ["README.md"]}"#,
        ),
    ] {
        assert_eq!(layout(entries, name, os), expected);
    }
}

/// Lints from another directory with a declared tool, on a computer without it.
fn lint_with(command: &str) -> (AnalysisStore, Result<String, String>) {
    let workspace = TempDir::new().unwrap();
    std::fs::create_dir(workspace.path().join("app")).unwrap();
    for file in ["app/main.py", "app/ruff.toml"] {
        std::fs::write(workspace.path().join(file), "").unwrap();
    }
    let source = format!(
        r#"{}
def host_which_optional(name):
    return ""

ctx = {{
    "label": {{"package": "app", "name": "lint", "id": "app/lint"}},
    "attr": {{"command": {command}, "cwd": "app", "data": ["ruff.toml"], "findings_exit_code": 2}},
    "configuration": {{"tokens": []}},
    "deps": [],
    "deps_by_role": {{"tools": [{{"label_id": "tool", "artifact_root": "out/tool", "executable": {{"path": "out/tool/bin/ruff"}}, "tool_executables": {{"ruff": "out/tool/bin/ruff"}}}}]}},
    "srcs": ["*.py"],
    "build_dir": ".struo/out/app/lint",
    "scratch_dir": ".struo/tmp/analysis/app/lint",
    "verb": "lint",
}}
_sarif_lint_impl(ctx)
result = "ok"
"#,
        all_prelude_source()
    );
    let store = AnalysisStore::new(
        workspace.path().to_path_buf(),
        "app".into(),
        ".struo/out/app/lint".into(),
    );
    with_active_store(store, || eval_prelude_source_to_repr(source))
}

#[test]
fn a_declared_linter_is_an_input_and_never_falls_back_to_the_computer() {
    let (store, result) = lint_with(r#"["ruff", "--out=$(REPORT)", "$(SRCS)"]"#);
    result.unwrap();
    let action = store.actions.last().unwrap();
    assert!(action.argv[0].ends_with("out/tool/bin/ruff"));
    assert!(action.argv[1].starts_with("--out=") && action.argv[1].ends_with("/report.sarif"));
    assert!(action.argv[2].ends_with("/app/main.py") && action.argv[2] != "app/main.py");
    assert!(action.stdout.is_none());
    assert!(action.cacheable);
    assert_eq!(action.success_exit_codes, [0, 2]);
    for input in ["out/tool", "app/main.py", "app/ruff.toml"] {
        assert!(action.inputs.iter().any(|path| path == input), "{input}");
    }

    let (store, result) = lint_with(r#"["ruff", "check"]"#);
    result.unwrap();
    let action = store.actions.last().unwrap();
    assert!(action.stdout.as_ref().unwrap().ends_with("/report.sarif"));

    for (command, code) in [
        (r#"["jq"]"#, "sarif_lint.program"),
        (r#"["ruff", "--files=$(SRCS)"]"#, "sarif_lint.sources"),
    ] {
        let (_, result) = lint_with(command);
        assert!(result.unwrap_err().contains(code), "{command}");
    }
}
