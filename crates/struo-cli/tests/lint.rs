#![cfg(unix)]

use std::process::Command;

use serde_json::Value;

// Each run adds a line to `runs`, which tells a new analysis from a saved one.
const LINTER: &str = r#"#!/bin/sh
echo run >> "$1"
printf '%s\n' '{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"Ruff","rules":[]}},"results":[{"ruleId":"F401","level":"warning","message":{"text":"imported but unused"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"main.py"},"region":{"startLine":1,"startColumn":1}}}]}]}]}' > "$2"
exit 1
"#;

fn lint(workspace: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace)
        .args(["--format", "json", "lint", "lint"])
        .env("XDG_CACHE_HOME", workspace.join("cache"))
        .env("STRUO_CACHE_PROVIDER", "local")
        .output()
        .unwrap()
}

// A rule like the ones the linting guide shows, for a linter that writes a file.
const RULE: &str = r#"def _demo_lint_impl(ctx):
    linter = ctx["deps_by_role"]["linter"][0]["executable"]["path"]
    sources = glob(ctx["srcs"])
    report = ctx["build_dir"] + "/report.sarif"
    if ctx["verb"] == "lint":
        run_action(
            argv = [execution_path(linter), ctx["attr"]["runs"], execution_path(report)] + sources,
            inputs = sources + [linter],
            outputs = [report],
            clean_paths = [report],
            create_dirs = [ctx["build_dir"]],
            success_exit_codes = [0, 1],
        )
    return {
        "affected_inputs": sources,
        "lint_info": {
            "outputs": {"sarif": report, "results": ctx["build_dir"] + "/results.json"},
            "scope": {"requested": sources},
        },
    }

demo_lint = target_kind(
    attrs = [attr("runs", "string", required = True)],
    deps = [dep("linter", ["struo_executable"], "The linter.", host = True)],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _demo_lint_impl,
)
"#;

fn workspace_with(linter: &str, rule: &str) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::write(root.join("linter.sh"), linter).unwrap();
    std::fs::write(root.join("main.py"), "import os\n").unwrap();
    std::fs::write(root.join("lint.star"), rule).unwrap();
    std::fs::write(
        root.join("struo.star"),
        format!(
            "load('lint.star', 'demo_lint')
genrule(name = 'linter', srcs = ['linter.sh'], outs = ['linter'], cmd = 'cat $< > $@', executable = True)
demo_lint(name = 'lint', srcs = ['*.py'], dependencies = {{'linter': ['linter']}}, runs = {:?})
",
            root.join("runs").to_str().unwrap()
        ),
    )
    .unwrap();
    workspace
}

#[test]
fn a_rule_the_repository_defines_reports_findings_and_reuses_them() {
    for printed in [false, true] {
        let workspace = if printed {
            workspace_with(
                &LINTER.replace(r#" > "$2""#, ""),
                &RULE.replace("clean_paths = [report]", "stdout = report"),
            )
        } else {
            workspace_with(LINTER, RULE)
        };
        let root = workspace.path();

        for _ in 0..2 {
            let output = lint(root);
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let record: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(record["schema"], "struo.lint_results.v1");
            assert_eq!(record["summary"]["warnings"], 1);
            assert_eq!(record["findings"][0]["rule_id"], "F401");
            assert_eq!(record["findings"][0]["location"]["path"], "main.py");
        }
        let runs = std::fs::read_to_string(root.join("runs")).unwrap();
        assert_eq!(runs.lines().count(), 1, "printed: {printed}");
    }
}

#[test]
fn a_linter_that_writes_no_report_fails_with_its_own_message() {
    let workspace = workspace_with(LINTER, RULE);
    let root = workspace.path();
    assert_eq!(lint(root).status.code(), Some(1));
    // The report of the first run must not stand in for the missing one.
    std::fs::write(
        root.join("linter.sh"),
        "#!/bin/sh\necho 'no such rule: X1' >&2\nexit 1\n",
    )
    .unwrap();

    let output = lint(root);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no such rule: X1"), "{stderr}");
}

#[test]
fn a_linter_that_prints_no_report_fails_with_its_own_message_every_time() {
    for cacheable in ["True", "False"] {
        for printed in ["", "{\"version\":", "{}"] {
            let workspace = workspace_with(
                &format!(
                    "#!/bin/sh\necho run >> \"$1\"\nprintf '%s' '{printed}'\necho 'no such rule: X1' >&2\nexit 1\n"
                ),
                &RULE.replace(
                    "clean_paths = [report]",
                    &format!("stdout = report, cacheable = {cacheable}"),
                ),
            );
            let root = workspace.path();

            for _ in 0..2 {
                let output = lint(root);
                assert_eq!(output.status.code(), Some(2), "{output:?}");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains("no such rule: X1"), "{stderr}");
            }
            let runs = std::fs::read_to_string(root.join("runs")).unwrap();
            assert_eq!(runs.lines().count(), 2, "{cacheable} {printed}");
        }
    }
}

#[test]
fn invalid_lint_provider_returns_diagnostics_before_actions_run() {
    let workspace = tempfile::tempdir().unwrap();
    let modules = workspace.path().join("modules");
    std::fs::create_dir_all(&modules).unwrap();
    std::fs::write(
        modules.join("lint.star"),
        r#"
def _invalid_lint_impl(ctx):
    write_path(ctx["build_dir"] + "/action-ran.txt", "ran")
    return {
        "lint_info": {
            "outputs": {
                "sarif": ctx["build_dir"] + "/report.sarif",
            },
        },
    }

invalid_lint = target_kind(
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _invalid_lint_impl,
)
"#,
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("struo.star"),
        r#"load("modules/lint.star", "invalid_lint")

modules(
    paths = ["modules/*.star"],
)

invalid_lint(
    name = "lint",
)
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_struo"))
        .arg("-C")
        .arg(workspace.path())
        .arg("--format")
        .arg("json")
        .arg("lint")
        .arg("lint")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error_line = stderr.lines().last().expect("structured error line");
    let error: Value = serde_json::from_str(error_line).unwrap_or_else(|error| {
        panic!("structured lint error did not decode: {error}; stderr: {stderr}")
    });
    assert_eq!(
        error["error"]["code"],
        Value::String("invalid_lint_provider_output".to_string())
    );
    assert_eq!(
        error["error"]["diagnostics"][0]["attribute"],
        Value::String("lint_info.outputs.results".to_string())
    );
    assert!(!workspace
        .path()
        .join(".struo/out/lint/action-ran.txt")
        .exists());
}
