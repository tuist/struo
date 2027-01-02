//! Each language runner normalizes its native report into
//! `struo.test_results.v1`. These tests drive the embedded runners against
//! canned native output and check that every attempt carries the duration
//! the native runner measured and the failure message it recorded, so the
//! run events report them instead of zero durations and empty failures.
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

use super::{all_prelude_source, eval_prelude_string_function_in, write_executable};

#[test]
fn pytest_uses_locked_packages_for_execution_and_discovery_without_host_pytest() {
    let dir = tempfile::TempDir::new().unwrap();
    for (verb, id) in [
        ("test", "tests:pytest"),
        ("test-discovery", "tests:pytest-discovery"),
    ] {
        let source = format!(
            r#"{}
def host_command(argv, merge_stderr = False):
    if argv[1:] != ["--version"]:
        fail("only tool versions are available on the host")
    return "1.0"
ctx = {{
    "label": {{"id": "tests", "name": "tests", "package": ""}},
    "attr": {{"packages": "deps"}},
    "deps_by_role": {{"packages": [{{"python_dependency_set": True, "python": "/bin/python3",
              "packages": "out/deps/packages", "identity": "locked",
              "names": ["pytest"],
              "affected_inputs": ["struo.lock/pypi/pytest.toml"]}}]}},
    "srcs": [], "build_dir": "out/tests", "verb": "{verb}",
}}
result = _json_encode(_python_pytest_impl(ctx)["test_discovery_inputs"])
"#,
            all_prelude_source(),
        );
        let store =
            super::AnalysisStore::new(dir.path().to_path_buf(), String::new(), "out".into());
        let (store, result) =
            super::with_active_store(store, || super::eval_prelude_source_to_repr(source));
        assert_eq!(result.unwrap(), r#"["struo.lock/pypi/pytest.toml"]"#);
        let action = super::action_by_identifier(&store, id);
        assert!(action
            .inputs
            .contains(&"struo.lock/pypi/pytest.toml".to_string()));
        assert!(action.inputs.contains(&"out/deps/packages".to_string()));
        assert_eq!(&action.argv[..2], ["/bin/python3", "-S"]);
        assert!(action
            .inputs
            .iter()
            .any(|input| input.ends_with("/project.json")));
    }
}

#[test]
fn dynamic_runner_home_resolves_at_execution_and_preserves_overrides() {
    let prelude = all_prelude_source();
    for kind in [
        "pytest_test",
        "rspec_test",
        "minitest_test",
        "vitest_test",
        "jest_test",
    ] {
        for override_home in [false, true] {
            let source = format!(
                r#"{prelude}
def _resolve_host_executable(value):
    return value
def host_command(argv, cwd = None, merge_stderr = False):
    return "1.0"
ctx = {{
    "label": {{"id": "pkg/tests", "name": "tests", "package": "pkg"}},
    "attr": {{"python": "python", "env": {env}}},
    "srcs": [],
    "build_dir": ".struo/out/pkg/tests",
    "verb": "query",
    "test": {{"batch_id": "batch-a"}},
}}
result = _json_encode({kind}["impl"](ctx)["test_info"]["command"]["env"])
"#,
                env = if override_home {
                    r#"{"HOME": "/custom/home"}"#
                } else {
                    "{}"
                }
            );
            let env: std::collections::BTreeMap<String, String> =
                serde_json::from_str(&super::eval_prelude_source_to_repr(source).unwrap()).unwrap();
            for root in ["/first-checkout", "/second-checkout"] {
                let resolved = struo_foundation::resolve_execution_env(&env, Path::new(root));
                let expected = if override_home {
                    "/custom/home".to_owned()
                } else {
                    format!("{root}/.struo/out/pkg/tests/test/batches/batch-a/home")
                };
                assert_eq!(resolved["HOME"], expected, "{kind}");
            }
        }
    }
}

fn runner_source(function: &str) -> String {
    eval_prelude_string_function_in(all_prelude_source(), function, "()").unwrap()
}

fn run(command: &mut Command) -> Output {
    command
        .output()
        .unwrap_or_else(|error| panic!("failed to spawn {command:?}: {error}"))
}

fn read_report(path: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("missing {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn only_attempt<'a>(report: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    let case = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap_or_else(|| panic!("missing case {name}: {report}"));
    let attempts = case["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1, "{report}");
    &attempts[0]
}

#[test]
fn shellspec_scoped_analysis_does_not_load_apple_rules() {
    use struo_frontend::analysis::{AnalysisEngine, AnalysisOptions};

    let dir = tempfile::TempDir::new().unwrap();
    let engine = AnalysisEngine::for_target_kinds(
        dir.path(),
        AnalysisOptions::default(),
        &std::collections::BTreeSet::from(["shellspec_test".to_owned()]),
    )
    .unwrap();
    assert!(engine.target_kind_has_impl("shellspec_test"));
    assert!(!engine.target_kind_has_impl("apple_application"));
}

#[test]
fn shellspec_reports_escape_strings_and_preserve_duplicate_case_identity() {
    let dir = tempfile::TempDir::new().unwrap();
    let spec = "spec/quoted\"\\\t_spec.sh";
    std::fs::create_dir(dir.path().join("spec")).unwrap();
    let name = "does not matches contains \".dot\" file\\path\t\r\u{0001}";
    std::fs::write(
        dir.path().join(spec),
        format!("Describe 'files'\n  It '{name}'\n  It '{name}'\nEnd\n"),
    )
    .unwrap();
    write_executable(
        &dir.path().join("shellspec"),
        "#!/bin/sh\nexit \"${SHELLSPEC_EXIT:-0}\"\n",
    );
    let target = "tests\"\\\t\n";
    let build_dir = "out\"\\\t\n";
    let source = format!(
        r#"{}
def host_which(name):
    return "/bin/sh" if name == "sh" else "/usr/bin/" + name
ctx = {{
    "label": {{"id": {target}, "name": "tests", "package": ""}},
    "attr": {{"shellspec": "./shellspec"}},
    "srcs": ["spec/**/*_spec.sh"],
    "build_dir": {build_dir},
    "verb": "test",
}}
result = repr(_shellspec_test_impl(ctx))
"#,
        all_prelude_source(),
        target = serde_json::to_string(target).unwrap(),
        build_dir = serde_json::to_string(build_dir).unwrap(),
    );
    let mut reports = Vec::new();
    for exit in [0, 0, 7] {
        let store =
            super::AnalysisStore::new(dir.path().to_path_buf(), String::new(), "out".into());
        let (store, result) =
            super::with_active_store(store, || super::eval_prelude_source_to_repr(source.clone()));
        result.unwrap();
        let action = super::action_by_identifier(&store, &format!("shellspec_test:{target}"));
        std::fs::create_dir_all(dir.path().join(build_dir).join("test")).unwrap();
        let output = run(Command::new(&action.argv[0])
            .args(&action.argv[1..])
            .env("HOME", dir.path().join(build_dir).join("test/home"))
            .env("SHELLSPEC_EXIT", exit.to_string())
            .current_dir(dir.path()));
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        reports.push(read_report(
            &dir.path().join(build_dir).join("test/test_results.json"),
        ));
    }
    assert_eq!(reports[0], reports[1]);
    assert_eq!(reports[0]["target"], target);
    assert_eq!(
        reports[0]["artifacts"]["logs"][0],
        format!("{build_dir}/test/shellspec.log")
    );
    assert_eq!(
        reports[0]["artifacts"]["native_results"][0],
        format!("{build_dir}/test/native_results.txt")
    );
    assert_eq!(reports[2]["status"], "failed");
    let cases = reports[0]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(case["name"], name);
        assert_eq!(case["file"], spec);
        assert_eq!(case["suite"], "quoted\"\\\t");
        assert_eq!(case["status"], "passed");
        assert_eq!(case["id"], format!("{spec}:{}", index + 2));
        assert_eq!(reports[2]["cases"][index]["id"], case["id"]);
        assert_eq!(reports[2]["cases"][index]["status"], "unknown");
    }
}

#[test]
fn javascript_adapter_reports_assertion_durations_and_failure_messages() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.mjs");
    std::fs::write(&adapter, runner_source("_javascript_test_adapter")).unwrap();
    let runner = dir.path().join("fake-runner.mjs");
    std::fs::write(
        &runner,
        r#"import fs from "node:fs"
const output = process.argv.find(arg => arg.startsWith("--outputFile=")).slice("--outputFile=".length)
const report = JSON.stringify({ testResults: [{ name: "tests/math.test.js", assertionResults: [
  { title: "adds", fullName: "math adds", ancestorTitles: ["math"], status: "passed", duration: 12.6, failureMessages: [] },
  { title: "divides", fullName: "math divides", ancestorTitles: ["math"], status: "failed", duration: 3, failureMessages: ["\u001b[31mExpected 2\u001b[39m", "Received 3"] },
  { title: "large failure", status: "failed", failureMessages: ["a".repeat(3997), "\u001b[31m🙂B\u001b[39mCUT".repeat(50000)] },
  { title: "later", fullName: "math later", ancestorTitles: ["math"], status: "pending", duration: null, failureMessages: [] },
  { title: "unmeasured", fullName: "math unmeasured", ancestorTitles: ["math"], status: "passed", failureMessages: [] },
] }] })
fs.writeFileSync(output, report)
fs.writeFileSync(output + '.original', report)
process.exit(7)
"#,
    )
    .unwrap();
    for runner_type in ["jest", "vitest"] {
        let output_dir = dir.path().join(runner_type);
        std::fs::create_dir(&output_dir).unwrap();
        let results = output_dir.join("test_results.json");
        let native = output_dir.join("native.json");
        let output = run(Command::new("node")
            .arg(&adapter)
            .args([
                "--struo-target",
                "pkg/tests",
                "--struo-runner-type",
                runner_type,
            ])
            .arg("--struo-runner")
            .arg(&runner)
            .args(["--struo-runner-via-node", "true"])
            .arg("--struo-native-results")
            .arg(&native)
            .arg("--struo-results")
            .arg(&results)
            .args(["--struo-source", "tests/math.test.js"])
            .current_dir(dir.path()));

        assert_eq!(output.status.code(), Some(7), "{output:?}");
        assert_eq!(
            std::fs::read(&native).unwrap(),
            std::fs::read(native.with_extension("json.original")).unwrap()
        );
        let report = read_report(&results);
        assert_eq!(report["status"], "failed");
        assert_eq!(report["runner"]["type"], runner_type);
        assert_eq!(
            only_attempt(&report, "adds"),
            &serde_json::json!({"status": "passed", "duration_ms": 13})
        );
        assert_eq!(
            only_attempt(&report, "divides"),
            &serde_json::json!({"status": "failed", "duration_ms": 3, "failure": {"message": "Expected 2\nReceived 3"}})
        );
        assert_eq!(
            only_attempt(&report, "large failure"),
            &serde_json::json!({"status": "failed", "failure": {"message": format!("{}\n🙂B", "a".repeat(3997))}})
        );
        assert_eq!(
            only_attempt(&report, "later"),
            &serde_json::json!({"status": "skipped"})
        );
        assert_eq!(
            only_attempt(&report, "unmeasured"),
            &serde_json::json!({"status": "passed"})
        );
    }
}

#[test]
fn javascript_selection_matches_file_and_full_name_and_rejects_extra_cases() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.mjs");
    std::fs::write(&adapter, runner_source("_javascript_test_adapter")).unwrap();
    let runner = dir.path().join("runner.mjs");
    std::fs::write(&runner, r"import fs from 'node:fs'
import { resolve } from 'node:path'
const output = process.argv.find(arg => arg.startsWith('--outputFile=')).slice('--outputFile='.length)
const assertion = (title, status) => ({ title, fullName: 'math [signed] ' + title, status })
const skipped = process.env.SKIPPED
fs.writeFileSync(output, JSON.stringify({ testResults: [
  { name: resolve('third.test.js'), assertionResults: [assertion('adds', 'passed')] },
  { name: resolve('first.test.js'), assertionResults: [assertion('adds', 'passed'), assertion('subtracts', process.env.EXTRA === 'name' ? 'passed' : skipped)] },
  { name: resolve('second.test.js'), assertionResults: [assertion('adds', process.env.EXTRA === 'file' ? 'passed' : skipped)] },
] }))
").unwrap();
    let results = dir.path().join("results.json");
    let native = dir.path().join("native.json");
    let first = "tests::%5B%22first.test.js%22%2C%22math%20%5Bsigned%5D%20adds%22%5D";
    let third = "tests::%5B%22third.test.js%22%2C%22math%20%5Bsigned%5D%20adds%22%5D";
    for runner_type in ["vitest", "jest"] {
        let execute = |extra| {
            let mut command = Command::new("node");
            command
                .arg(&adapter)
                .args([
                    "--struo-target",
                    "tests",
                    "--struo-runner-type",
                    runner_type,
                ])
                .args(["--struo-runner-via-node", "true", "--struo-runner"])
                .arg(&runner)
                .arg("--struo-native-results")
                .arg(&native)
                .arg("--struo-results")
                .arg(&results)
                .args(["--struo-test-unit", first, "--struo-test-unit", third])
                .current_dir(dir.path())
                .env("EXTRA", extra)
                .env(
                    "SKIPPED",
                    if runner_type == "jest" {
                        "pending"
                    } else {
                        "skipped"
                    },
                );
            run(&mut command)
        };
        let output = execute("");
        assert!(output.status.success(), "{output:?}");
        let report = read_report(&results);
        struo_foundation::validate_test_results_for_units(
            &report,
            "tests",
            &[first.into(), third.into()],
        )
        .unwrap();
        assert_eq!(report["summary"]["passed"], 2, "{report}");
        assert_eq!(report["cases"][0]["id"], third);
        assert_eq!(report["cases"][1]["id"], first);
        for extra in ["name", "file"] {
            let output = execute(extra);
            assert_eq!(output.status.code(), Some(2));
            assert!(String::from_utf8_lossy(&output.stderr)
                .contains("runner executed an unrequested test unit"));
        }
    }
}

#[test]
fn javascript_inventory_sorts_exact_ids_and_removes_incomplete_results() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.mjs");
    std::fs::write(&adapter, runner_source("_javascript_test_adapter")).unwrap();
    let runner = dir.path().join("runner.mjs");
    std::fs::write(
        &runner,
        r#"import fs from "node:fs"
if (!process.argv.includes("(?!)")) process.exit(9)
if (process.env.MODE === "missing") process.exit(0)
const output = process.argv.find(arg => arg.startsWith("--outputFile=")).slice("--outputFile=".length)
const later = { title: "case", fullName: "same [name]", status: "pending" }
const earlier = { title: "case", ancestorTitles: ["same"], status: "skipped" }
if (process.env.MODE === "bad-ancestors") later.ancestorTitles = "same"
if (process.env.MODE === "bad-messages") later.failureMessages = "unexpected failure"
const assertions = process.env.MODE === "duplicates" ? [earlier, earlier] : [earlier]
fs.writeFileSync(output, JSON.stringify({ success: process.env.MODE !== "unsuccessful", testResults: [
  { name: "z.test.js", assertionResults: [later] },
  { name: "a.test.js", assertionResults: assertions },
] }))
if (process.env.MODE === "exit") process.exit(7)
"#,
    )
    .unwrap();
    for runner_type in ["jest", "vitest"] {
        let result = dir.path().join(format!("{runner_type}-inventory.json"));
        let execute = |mode| {
            run(Command::new("node")
                .arg(&adapter)
                .args([
                    "--struo-target",
                    "tests",
                    "--struo-runner-type",
                    runner_type,
                    "--struo-runner-via-node",
                    "true",
                    "--struo-runner",
                ])
                .arg(&runner)
                .args(["--struo-native-results", "native.json", "--struo-results"])
                .arg(&result)
                .arg("--struo-inventory")
                .current_dir(dir.path())
                .env("MODE", mode))
        };
        for (mode, exit) in [
            ("duplicates", 2),
            ("unsuccessful", 2),
            ("exit", 7),
            ("bad-ancestors", 2),
            ("bad-messages", 2),
            ("missing", 2),
        ] {
            let output = execute("success");
            assert!(output.status.success(), "{output:?}");
            assert_eq!(
                read_report(&result),
                serde_json::json!({
                    "schema": "struo.test_inventory.v1", "target": "tests", "units": [
                        "tests::%5B%22a.test.js%22%2C%22same%20case%22%5D",
                        "tests::%5B%22z.test.js%22%2C%22same%20%5Bname%5D%22%5D",
                    ],
                })
            );
            assert_eq!(execute(mode).status.code(), Some(exit));
            assert!(!result.exists(), "retained stale inventory after {mode}");
        }
    }
}

#[test]
fn javascript_suite_units_preserve_duplicate_assertions_and_propagate_failures() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.mjs");
    std::fs::write(&adapter, runner_source("_javascript_test_adapter")).unwrap();
    let runner = dir.path().join("runner.mjs");
    std::fs::write(&runner, r"import fs from 'node:fs'
const output = process.argv.find(arg => arg.startsWith('--outputFile=')).slice('--outputFile='.length)
const failed = process.env.FAIL === 'true'
fs.writeFileSync(output, JSON.stringify({success: !failed, testResults: [{name: 'duplicate.test.js', assertionResults: [
  {title: 'same', fullName: 'same', status: 'passed'},
  {title: 'same', fullName: 'same', status: failed ? 'failed' : 'passed', failureMessages: failed ? ['intentional failure'] : []},
  {title: 'later', fullName: 'later', status: 'pending'}
]}]}))
fs.writeSync(1, 'x'.repeat(1100000))
process.exit(failed ? 1 : 0)
").unwrap();
    let results = dir.path().join("results.json");
    let native = dir.path().join("native.json");
    for runner_type in ["vitest", "jest"] {
        for unit in ["case", "suite"] {
            for failed in [false, true] {
                let output = run(Command::new("node")
                    .arg(&adapter)
                    .args([
                        "--struo-target",
                        "pkg/tests",
                        "--struo-runner-type",
                        runner_type,
                    ])
                    .args(if unit == "suite" {
                        &["--struo-unit", "suite"][..]
                    } else {
                        &[]
                    })
                    .args(["--struo-runner-via-node", "true"])
                    .arg("--struo-runner")
                    .arg(&runner)
                    .arg("--struo-native-results")
                    .arg(&native)
                    .arg("--struo-results")
                    .arg(&results)
                    .env("FAIL", failed.to_string())
                    .current_dir(dir.path()));
                assert_eq!(output.status.success(), !failed);
                assert_eq!(output.stdout.len(), 1_100_000);
                let report = read_report(&results);
                let native_report = read_report(&native);
                let assertions = native_report["testResults"][0]["assertionResults"]
                    .as_array()
                    .unwrap();
                assert_eq!(assertions.len(), 3);
                assert_eq!(assertions[0]["fullName"], assertions[1]["fullName"]);
                assert_eq!(
                    assertions[1]["status"],
                    if failed { "failed" } else { "passed" }
                );
                struo_foundation::validate_test_results(&report, "pkg/tests").unwrap();
                assert_eq!(report["selection_supported"], false);
                assert_eq!(report["summary"]["total"], 1);
                assert_eq!(report["cases"][0]["id"], "pkg/tests::suite");
                assert_eq!(
                    report["cases"][0]["status"],
                    if failed { "failed" } else { "passed" }
                );
                assert_eq!(
                    report["runner"]["metadata"]["native_summary"],
                    serde_json::json!({"total":3,"passed":2-u8::from(failed),"failed":u8::from(failed),"skipped":1})
                );
            }
        }
        let output = run(Command::new("node")
            .arg(&adapter)
            .args([
                "--struo-target",
                "pkg/tests",
                "--struo-runner-type",
                runner_type,
            ])
            .args(["--struo-runner-via-node", "true"])
            .arg("--struo-runner")
            .arg(&runner)
            .arg("--struo-native-results")
            .arg(&native)
            .arg("--struo-results")
            .arg(&results)
            .args([
                "--struo-test-unit",
                "pkg/tests::%5B%22duplicate.test.js%22%2C%22same%22%5D",
            ])
            .current_dir(dir.path()));
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr)
            .contains("selected full test names are ambiguous; run the whole target"));
    }
}

#[test]
fn javascript_suite_units_declare_unsupported_case_selection() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.mjs");
    std::fs::write(&adapter, runner_source("_javascript_test_adapter")).unwrap();
    let output = run(Command::new("node").arg(&adapter).args([
        "--struo-unit",
        "suite",
        "--struo-test-unit",
        "pkg/tests::suite",
    ]));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("suite units do not support test-unit filtering"));
    for runner_type in ["vitest", "jest"] {
        let source = format!(
            r#"{}
def _resolve_host_executable(value):
    return value
ctx = {{"label": {{"id": "pkg/tests", "name": "tests", "package": "pkg"}}, "attr": {{"unit": "suite"}}, "srcs": [], "build_dir": ".struo/out/pkg/tests", "verb": "query"}}
result = _json_encode({runner_type}_test["impl"](ctx)["test_info"])
"#,
            all_prelude_source()
        );
        let info: serde_json::Value =
            serde_json::from_str(&super::eval_prelude_source_to_repr(source).unwrap()).unwrap();
        assert_eq!(info["listing"]["supported"], false);
        assert_eq!(info["filtering"]["case_filtering"], "unsupported");
        assert_eq!(
            info["sharding"],
            serde_json::json!({"supported":false,"granularity":"target"})
        );
    }
}

#[test]
fn pytest_adapter_reports_one_attempt_per_test_with_failure_text() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.py");
    std::fs::write(&adapter, runner_source("_python_pytest_adapter")).unwrap();
    let fake = dir.path().join("fake");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(
        fake.join("pytest.py"),
        r#"class Item:
    def __init__(self, nodeid):
        self.nodeid = nodeid
        self.name = nodeid.split("::")[-1]


class Session:
    items = [Item("tests/test_math.py::test_adds"), Item("tests/test_math.py::test_divides"), Item("tests/test_math.py::test_later")]


class Report:
    def __init__(self, nodeid, when, outcome, duration, text=""):
        self.nodeid = nodeid
        self.when = when
        self.passed = outcome == "passed"
        self.skipped = outcome == "skipped"
        self.duration = duration
        self.longreprtext = text


def hookimpl(**kwargs):
    return lambda function: function


def main(args, plugins):
    plugin = plugins[0]
    plugin.pytest_collection_finish(Session())
    class SubTestReport(Report):
        context = object()
    class SubtestReport(Report):
        context = object()
    for report in (SubTestReport, SubtestReport):
        plugin.pytest_runtest_logreport(report("tests/test_math.py::test_adds", "call", "skipped", 0.01))
    for when, duration in (("setup", 0.001), ("call", 0.0204), ("teardown", 0.0012)):
        plugin.pytest_runtest_logreport(Report("tests/test_math.py::test_adds", when, "passed", duration))
    plugin.pytest_runtest_logreport(Report("tests/test_math.py::test_divides", "setup", "passed", 0.001))
    plugin.pytest_runtest_logreport(SubTestReport("tests/test_math.py::test_divides", "call", "failed", 0.003, "assert 3 == 2"))
    plugin.pytest_runtest_logreport(Report("tests/test_math.py::test_divides", "call", "passed", 0.004))
    plugin.pytest_runtest_logreport(Report("tests/test_math.py::test_divides", "teardown", "passed", 0.001))
    plugin.pytest_runtest_logreport(Report("tests/test_math.py::test_later", "setup", "skipped", 0.0, "skipped"))
    return 1
"#,
    )
    .unwrap();
    let results = dir.path().join("out/test_results.json");

    let output = run(Command::new("python3")
        .arg(&adapter)
        .arg("--struo-results")
        .arg(&results)
        .arg("--struo-native-results")
        .arg(dir.path().join("out/native.json"))
        .args([
            "--struo-target",
            "pkg/tests",
            "--struo-source",
            "tests/test_math.py",
        ])
        .env("PYTHONPATH", &fake)
        .current_dir(dir.path()));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = read_report(&results);
    assert_eq!(report["summary"]["total"], 3, "{report}");
    assert_eq!(
        only_attempt(&report, "test_adds"),
        &serde_json::json!({"status": "passed", "duration_ms": 22})
    );
    assert_eq!(
        only_attempt(&report, "test_divides"),
        &serde_json::json!({"status": "failed", "duration_ms": 6, "failure": {"message": "assert 3 == 2"}})
    );
    assert_eq!(
        only_attempt(&report, "test_later"),
        &serde_json::json!({"status": "skipped"})
    );
}

fn check_pytest_collection(dir: &std::path::Path, cases: &str) {
    std::fs::write(
        dir.join("adapter.py"),
        runner_source("_python_pytest_adapter"),
    )
    .unwrap();
    std::fs::write(
        dir.join("check_collection.py"),
        format!("import json\nimport subprocess\nimport sys\n{cases}"),
    )
    .unwrap();
    let output = run(Command::new("pytest")
        .args(["-q", "check_collection.py"])
        .env("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1")
        .current_dir(dir));
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn pytest_adapter_preserves_native_ignores_source_boundaries_and_exact_selection() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("tests")).unwrap();
    std::fs::create_dir(dir.path().join("tests/ignored_dir")).unwrap();
    std::fs::write(
        dir.path().join("tests/ignored_dir/test_nested.py"),
        "raise RuntimeError('ignored directory imported')\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("tests/conftest.py"),
        "collect_ignore = ['test_ignored.py', 'ignored_dir']\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("tests/test_ignored.py"),
        "raise RuntimeError('ignored module imported')\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("tests/test_outside.py"),
        "raise RuntimeError('outside target imported')\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("tests/test_kept.py"), "def test_pass():\n    assert True\ndef test_fail():\n    assert False, 'intentional failure'\n").unwrap();
    check_pytest_collection(
        dir.path(),
        r"
def test_collection():
    native = subprocess.run([sys.executable, '-m', 'pytest', '-q', 'tests', '--ignore=tests/test_outside.py'], capture_output=True, text=True)
    assert native.returncode == 1, native.stdout + native.stderr
    assert '1 failed, 1 passed' in native.stdout
    explicit = subprocess.run([sys.executable, '-m', 'pytest', '-q', 'tests/test_ignored.py'], capture_output=True, text=True)
    assert explicit.returncode == 2, explicit.stdout + explicit.stderr
    assert 'ignored module imported' in explicit.stdout
    command = [sys.executable, 'adapter.py', '--struo-target', 'tests', '--struo-source', 'tests/test_ignored.py', '--struo-source', 'tests/ignored_dir/test_nested.py', '--struo-source', 'tests/test_kept.py', '--struo-results', 'out/results.json', '--struo-native-results', 'out/native.json']
    for selected, expected_code, expected_names in [
        (None, 1, ['test_fail', 'test_pass']),
        ('tests/test_kept.py::test_pass', 0, ['test_pass']),
        ('tests/test_kept.py::test_fail', 1, ['test_fail']),
        ('tests/test_ignored.py::test_any', 4, []),
    ]:
        args = command + (['--struo-test-unit', 'tests::' + selected] if selected else []) + ['--', '-q']
        result = subprocess.run(args, capture_output=True, text=True)
        assert result.returncode == expected_code, result.stdout + result.stderr
        report = json.load(open('out/results.json'))
        assert sorted(case['name'] for case in report['cases']) == expected_names, report
        assert 'ignored module imported' not in result.stdout
        assert 'ignored directory imported' not in result.stdout
        assert 'outside target imported' not in result.stdout

    discovery = command + ['--struo-inventory', '--', '-q']
    result = subprocess.run(discovery, capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
    inventory = json.load(open('out/results.json'))
    assert inventory == {'schema': 'struo.test_inventory.v1', 'target': 'tests',
                         'units': ['tests::tests/test_kept.py::test_fail', 'tests::tests/test_kept.py::test_pass']}, inventory
    from pathlib import Path
    Path('tests/test_broken.py').write_text('raise RuntimeError()\n')
    result = subprocess.run(command + ['--struo-inventory', '--struo-source', 'tests/test_broken.py', '--', '-q'], capture_output=True, text=True)
    assert result.returncode == 2, result.stdout + result.stderr
    assert not Path('out/results.json').exists(), 'failed collection reused the previous complete inventory'

    for source in ['tests/test_ignored.py', 'tests/ignored_dir/test_nested.py']:
        ignored = [sys.executable, 'adapter.py', '--struo-target', 'tests', '--struo-source', source, '--struo-results', 'out/ignored.json', '--struo-native-results', 'out/ignored-native.json', '--', '-q']
        result = subprocess.run(ignored, capture_output=True, text=True)
        assert result.returncode == 5, result.stdout + result.stderr
        assert json.load(open('out/ignored.json'))['cases'] == []

    with open('tests/conftest.py', 'a') as file:
        file.write('\ndef pytest_ignore_collect(collection_path):\n    if collection_path.name == \'test_outside.py\':\n        return False\n')
    native = subprocess.run([sys.executable, '-m', 'pytest', '-q', 'tests/test_kept.py::test_pass'], capture_output=True, text=True)
    assert native.returncode == 0, native.stdout + native.stderr
    result = subprocess.run(command + ['--struo-test-unit', 'tests::tests/test_kept.py::test_pass', '--', '-q'], capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
    assert [case['name'] for case in json.load(open('out/results.json'))['cases']] == ['test_pass']
    assert 'outside target imported' not in result.stdout

def test_package_configuration():
    from pathlib import Path
    Path('package/src').mkdir(parents=True)
    Path('package/tests').mkdir()
    Path('package/pytest.ini').write_text('[pytest]\npythonpath = src\n')
    Path('package/src/owned_module.py').write_text('VALUE = 42\n')
    Path('package/tests/test_config.py').write_text('from owned_module import VALUE\ndef test_import():\n    assert VALUE == 42\n')
    native = subprocess.run([sys.executable, '-m', 'pytest', '-q', 'package/tests/test_config.py'], capture_output=True, text=True)
    assert native.returncode == 0, native.stdout + native.stderr
    command = [sys.executable, 'adapter.py', '--struo-target', 'tests', '--struo-source', 'package/tests/test_config.py', '--struo-results', 'out/package.json', '--struo-native-results', 'out/package-native.json']
    for selection in [[], ['--struo-test-unit', 'tests::tests/test_config.py::test_import']]:
        result = subprocess.run(command + selection + ['--', '-q'], capture_output=True, text=True)
        assert result.returncode == 0, result.stdout + result.stderr
        report = json.load(open('out/package.json'))
        assert [case['name'] for case in report['cases']] == ['test_import']
",
    );
}

#[test]
fn pytest_adapter_collects_staged_projects_with_native_configuration() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("native.py"),
        runner_source("_python_native_runner"),
    )
    .unwrap();
    check_pytest_collection(
        dir.path(),
        r"
def test_staged_project():
    from pathlib import Path
    import os, pytest
    Path('nested').mkdir()
    Path('nested/data.txt').write_text('fixture')
    Path('nested/test_cli.py').write_text('''from pathlib import Path
import subprocess, sys, pytest
def test_data():
    assert Path('data.txt').read_text() == 'fixture'
def test_cli():
    output = subprocess.check_output(['pytest', '--version'], text=True)
    assert pytest.__version__ in output
''')
    Path('project.json').write_text(json.dumps(dict(root='nested', build=False, links={}, files=['nested/data.txt', 'nested/test_cli.py'], packages=str(Path(pytest.__file__).parent.parent))))
    command = [sys.executable, 'native.py', '', 'project.json', 'adapter.py', '--struo-target', 'nested/tests', '--struo-source', 'nested/test_cli.py', '--struo-results', 'out/nested.json', '--struo-native-results', 'out/native.json']
    for selection in [[], ['--struo-test-unit', 'nested/tests::test_cli.py::test_data']]:
        result = subprocess.run(command + selection, env=dict(os.environ, PATH=os.defpath), capture_output=True, text=True)
        assert result.returncode == 0, result.stdout + result.stderr
        report = json.load(open('out/nested.json'))
        assert report['summary']['passed'] == (1 if selection else 2)

    Path('nested/check_extra.py').write_text('def test_extra(): assert False\n')
    project = json.load(open('project.json'))
    project['files'].extend(['nested/check_extra.py', 'nested/pytest.ini'])
    for config in ['[pytest]\npython_files = test_*.py check_*.py\n', '[pytest]\ntestpaths = unit check_extra.py\n']:
        Path('nested/pytest.ini').write_text(config)
        if 'testpaths' in config:
            Path('nested/unit').mkdir()
            Path('nested/unit/test_ok.py').write_text('def test_ok(): pass\n')
            project['files'].append('nested/unit/test_ok.py')
        Path('project.json').write_text(json.dumps(project))
        result = subprocess.run(command, capture_output=True, text=True)
        assert result.returncode == 1, result.stdout + result.stderr
        report = json.load(open('out/nested.json'))
        assert report['summary']['failed'] == 1
        assert report['summary']['passed'] == (1 if 'testpaths' in config else 2)

    project.update(root=None, files=[])
    Path('nested/pytest.ini').unlink()
    Path('project.json').write_text(json.dumps(project))
    result = subprocess.run(command + ['--struo-test-unit', 'nested/tests::nested/test_cli.py::test_cli'], env=dict(os.environ, PATH=os.defpath), capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
",
    );
}

#[test]
fn pytest_adapter_preserves_lexical_source_ancestor_boundaries() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("adapter.py"),
        runner_source("_python_pytest_adapter"),
    )
    .unwrap();
    std::fs::write(dir.path().join("check_collection.py"), r"import json
import subprocess
import sys

def test_source_ancestor_boundaries():
    from pathlib import Path
    for folder in ['scoped', 'scoped/nested', 'scoped/nested_extra', 'scoped/nested_extra/deeper']:
        Path(folder).mkdir()
    Path('scoped/nested_extra/deeper/test_kept.py').write_text('def test_deep(): pass\n')
    Path('scoped/nested/conftest.py').write_text('raise RuntimeError(\'sibling directory was entered\')\n')
    Path('scoped/test_root.py').write_text('def test_root(): pass\n')
    Path('test_top.py').write_text('def test_top(): pass\n')
    command = [sys.executable, 'adapter.py', '--struo-target', 'tests',
               '--struo-source', 'scoped/./nested_extra/deeper/test_kept.py',
               '--struo-source', 'scoped/test_root.py', '--struo-source', 'test_top.py',
               '--struo-results', 'out/ancestors.json', '--struo-native-results', 'out/ancestors-native.json']
    result = subprocess.run(command + ['--struo-inventory', '--', '-q'], capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
    assert json.load(open('out/ancestors.json'))['units'] == [
        'tests::scoped/nested_extra/deeper/test_kept.py::test_deep',
        'tests::scoped/test_root.py::test_root',
        'tests::test_top.py::test_top',
    ]

    Path('aliases').mkdir()
    Path('aliases/linked').symlink_to('../scoped/nested_extra', target_is_directory=True)
    Path('aliases/unlisted').symlink_to('../scoped/nested_extra', target_is_directory=True)
    command = [sys.executable, 'adapter.py', '--struo-target', 'tests',
               '--struo-source', 'aliases/linked/deeper/test_kept.py',
               '--struo-results', 'out/symlink.json', '--struo-native-results', 'out/symlink-native.json']
    result = subprocess.run(command + ['--struo-inventory', '--', '-q'], capture_output=True, text=True)
    assert result.returncode == 0, result.stdout + result.stderr
    assert json.load(open('out/symlink.json'))['units'] == [
        'tests::aliases/linked/deeper/test_kept.py::test_deep',
    ]

def test_windows_lexical_boundaries(monkeypatch):
    import ntpath
    from pathlib import PureWindowsPath
    from types import SimpleNamespace
    import adapter
    monkeypatch.setattr(adapter, 'os', SimpleNamespace(path=ntpath, sep=ntpath.sep))
    sources = [r'C:\suite\nested\test_file.py', r'\\server\share\suite\test_unc.py']
    plugin = adapter.StruoPlugin('tests', sources, [])
    class Directory(PureWindowsPath):
        def is_dir(self):
            return True
    for path, allowed in [(r'C:\suite\nested', True), (r'C:/suite', True), (r'C:\suite\nest', False),
                          (r'c:\suite', False), ('C:\\', False), (r'\\server\share\suite', True),
                          ('\\\\server\\share\\', False), (r'\\server\share\other', False)]:
        hook = plugin.pytest_ignore_collect(Directory(path))
        next(hook)
        forced = []
        try:
            hook.send(SimpleNamespace(force_result=forced.append))
        except StopIteration:
            pass
        assert forced == ([] if allowed else [True]), path
").unwrap();
    let output = run(Command::new("pytest")
        .args(["-q", "check_collection.py"])
        .env("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1")
        .current_dir(dir.path()));
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn pytest_isolated_coverage_preserves_universe_and_rejects_child_process_evidence() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("adapter.py"),
        runner_source("_python_pytest_adapter"),
    )
    .unwrap();
    std::fs::write(dir.path().join("alpha.py"), "def value():\n    return 41\n").unwrap();
    std::fs::write(dir.path().join("beta.py"), "def value():\n    return 17\n").unwrap();
    std::fs::write(
        dir.path().join("test_cases.py"),
        r"import pytest
def test_alpha():
    import alpha
    assert alpha.value() == 41
def test_beta():
    import beta
    assert beta.value() == 17
def test_child():
    import subprocess, sys
    subprocess.run([sys.executable, '-c', 'import alpha; alpha.value()'], check=True)
def test_skipped():
    pytest.skip('not measured')
def test_failure():
    assert False
",
    )
    .unwrap();
    std::fs::write(dir.path().join("check_coverage.py"), r"import json, subprocess, sys
from pathlib import Path
def test_measurements():
    for name, code in [('alpha', 0), ('beta', 0), ('child', 0), ('skipped', 0), ('failure', 1)]:
        command = [sys.executable, 'adapter.py', '--struo-target', 'tests', '--struo-source', 'test_cases.py', '--struo-test-unit', 'tests::test_cases.py::test_' + name, '--struo-results', 'out/' + name + '.json', '--struo-native-results', 'out/' + name + '-native.json', '--struo-coverage-source', 'alpha.py', '--struo-coverage-source', 'beta.py', '--', '-q']
        result = subprocess.run(command, capture_output=True, text=True)
        assert result.returncode == code, result.stdout + result.stderr
        report = json.loads(Path('out/' + name + '.json').read_text())
        assert len(report['cases']) == 1, report
        assert report['coverage']['partial'] == (name in ['child', 'failure']), report
        assert [file['path'] for file in report['coverage']['files']] == ['alpha.py', 'beta.py'], report
").unwrap();
    let output = run(Command::new("pytest")
        .args(["-q", "check_coverage.py"])
        .env("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1")
        .current_dir(dir.path()));
    assert!(output.status.success(), "{output:?}");
    let inventory = serde_json::json!({"schema":"struo.test_inventory.v1", "target":"tests", "units":["tests::test_cases.py::test_alpha", "tests::test_cases.py::test_beta"]});
    let result = struo_foundation::merge_test_coverage(
        "tests",
        &inventory,
        [
            Ok(read_report(&dir.path().join("out/alpha.json"))),
            Ok(read_report(&dir.path().join("out/beta.json"))),
        ],
        false,
    )
    .unwrap();
    assert_eq!(result["coverage"]["partial"], false);
    assert_eq!(
        result["coverage_evidence"]["paths"],
        serde_json::json!(["alpha.py", "beta.py"])
    );
    assert_eq!(
        result["coverage_evidence"]["scopes"][0]["files"],
        serde_json::json!([0])
    );
    assert_eq!(
        result["coverage_evidence"]["scopes"][1]["files"],
        serde_json::json!([1])
    );
    let skipped = read_report(&dir.path().join("out/skipped.json"));
    let result = struo_foundation::merge_test_coverage("tests", &serde_json::json!({"schema":"struo.test_inventory.v1","target":"tests","units":["tests::test_cases.py::test_skipped"]}), [Ok(skipped)], false).unwrap();
    assert_eq!(result["status"], "passed");
    assert_eq!(result["coverage"]["partial"], true);
    assert_eq!(result["coverage_evidence"]["scopes"], serde_json::json!([]));
}

#[test]
fn rspec_adapter_reports_example_run_time_and_exception() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.rb");
    std::fs::write(&adapter, runner_source("_ruby_rspec_adapter")).unwrap();
    let runner = dir.path().join("fake-rspec");
    write_executable(
        &runner,
        r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--out" ]; then out="$2"; fi
  shift
done
cat > "$out" <<'JSON'
{"examples": [
  {"id": "./spec/math_spec.rb[1:1]", "full_description": "math adds", "status": "passed", "file_path": "./spec/math_spec.rb", "line_number": 2, "run_time": 0.0156},
  {"id": "./spec/math_spec.rb[1:2]", "full_description": "math divides", "status": "failed", "file_path": "./spec/math_spec.rb", "line_number": 5, "run_time": 0.002, "exception": {"class": "RSpec::Expectations::ExpectationNotMetError", "message": "expected: 2\n     got: 3"}},
  {"id": "./spec/math_spec.rb[1:3]", "full_description": "math later", "status": "pending", "file_path": "./spec/math_spec.rb", "line_number": 8, "run_time": 0.0}
]}
JSON
exit 1
"#,
    );
    let results = dir.path().join("out/test_results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();

    let output = run(Command::new("ruby")
        .arg(&adapter)
        .arg("--struo-results")
        .arg(&results)
        .arg("--struo-native-results")
        .arg(dir.path().join("out/native.json"))
        .arg("--struo-runner")
        .arg(&runner)
        .args([
            "--struo-target",
            "pkg/specs",
            "--struo-source",
            "spec/math_spec.rb",
        ])
        .current_dir(dir.path()));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = read_report(&results);
    assert_eq!(
        only_attempt(&report, "math adds"),
        &serde_json::json!({"status": "passed", "duration_ms": 16})
    );
    assert_eq!(
        only_attempt(&report, "math divides"),
        &serde_json::json!({"status": "failed", "duration_ms": 2, "failure": {"message": "RSpec::Expectations::ExpectationNotMetError: expected: 2\n     got: 3"}})
    );
    assert_eq!(
        only_attempt(&report, "math later"),
        &serde_json::json!({"status": "skipped"})
    );
}

#[test]
fn rspec_reporting_preserves_application_cli_format_detection() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.rb");
    std::fs::write(&adapter, runner_source("_ruby_rspec_adapter")).unwrap();
    std::fs::write(
        dir.path().join("cli_spec.rb"),
        r"RSpec.describe 'application CLI' do
  it 'keeps text output' do
    index = ARGV.index('--format')
    json_output = index && ['json', 'j'].include?(ARGV[index + 1])
    expect(json_output).to be_falsey
  end
  it 'propagates failures' do
    expect(ENV['INTENTIONAL_FAILURE']).not_to eq('true')
  end
end
",
    )
    .unwrap();
    let results = dir.path().join("results.json");
    for failed in [false, true] {
        let output = run(Command::new("ruby")
            .arg(&adapter)
            .arg("--struo-results")
            .arg(&results)
            .arg("--struo-native-results")
            .arg(dir.path().join("native.json"))
            .args([
                "--struo-runner",
                "rspec",
                "--struo-target",
                "tests",
                "--struo-source",
                "cli_spec.rb",
            ])
            .env("INTENTIONAL_FAILURE", failed.to_string())
            .current_dir(dir.path()));
        assert_eq!(output.status.success(), !failed, "{output:?}");
        let report = read_report(&results);
        assert_eq!(report["summary"]["total"], 2);
        assert_eq!(
            only_attempt(&report, "application CLI keeps text output")["status"],
            "passed"
        );
        assert_eq!(report["summary"]["failed"], u8::from(failed));
    }
}

#[test]
fn rspec_inventory_uses_native_ids_without_normalizing_execution_results() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("adapter.rb"),
        runner_source("_ruby_rspec_adapter"),
    )
    .unwrap();
    write_executable(
        &dir.path().join("runner"),
        r#"#!/bin/sh
[ "$1,$2,$3,$4,$5,$6,$7,$8" = '--tag,fast,spec.rb,--format,RSpec::Core::Formatters::JsonFormatter,--out,native.json,--dry-run' ] || exit 9
printf '{"examples":[{"id":"./spec.rb[1:2]","exception":"not an execution report"},{"file_path":"./spec.rb","line_number":5}]}' > "$7"
exit "${DISCOVERY_EXIT:-0}"
"#,
    );
    let mut command = Command::new("ruby");
    command.current_dir(dir.path()).args([
        "adapter.rb",
        "--struo-target",
        "tests",
        "--struo-runner",
        "./runner",
        "--struo-results",
        "inventory.json",
        "--struo-native-results",
        "native.json",
        "--struo-source",
        "spec.rb",
        "--struo-inventory",
        "--",
        "--tag",
        "fast",
    ]);
    let output = run(&mut command);
    assert!(output.status.success(), "{output:?}");
    let inventory = dir.path().join("inventory.json");
    assert_eq!(
        read_report(&inventory),
        serde_json::json!({"schema": "struo.test_inventory.v1", "target": "tests", "units": ["tests::./spec.rb:5", "tests::./spec.rb[1:2]"]})
    );
    let output = run(command.env("DISCOVERY_EXIT", "7"));
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert!(
        !inventory.exists(),
        "failed discovery left a stale inventory"
    );
}

#[test]
fn compact_rspec_inventory_matches_native_filters_and_refuses_failure() {
    let dir = tempfile::tempdir().unwrap();
    for (file, function) in [
        ("adapter.rb", "_ruby_rspec_adapter"),
        ("formatter.rb", "_ruby_rspec_inventory_formatter"),
    ] {
        std::fs::write(dir.path().join(file), runner_source(function)).unwrap();
    }
    std::fs::write(
        dir.path().join("example_spec.rb"),
        "raise 'load failure' if ENV['INVENTORY_LOAD_FAILURE']\nRSpec.describe 'suite' do\n  it('excluded') { raise 'body executed' }\n  context 'nested' do\n    it('selected', fast: true) { raise 'body executed' }\n    it('pending', fast: true)\n  end\nend\n",
    )
    .unwrap();
    let fixture = dir.path();
    write_executable(
        &fixture.join("malformed-runner"),
        r#"#!/bin/sh
while [ "$#" -gt 1 ]; do
  if [ "$1" = --out ]; then printf '%s' "$BAD_IDS" > "$2"; exit 0; fi
  shift
done
exit 8
"#,
    );
    for compact in [false, true] {
        let adapter = |runner: &str| {
            let mut command = Command::new("ruby");
            command.current_dir(fixture).args([
                "adapter.rb",
                "--struo-target",
                "tests",
                "--struo-runner",
                runner,
                "--struo-results",
                "inventory.json",
                "--struo-native-results",
                "native.json",
                "--struo-source",
                "example_spec.rb",
                "--struo-inventory",
            ]);
            if compact {
                command.args(["--struo-inventory-formatter", "./formatter.rb"]);
            }
            command
        };
        let mut command = adapter("rspec");
        let output = run(command.args(["--", "--tag", "fast", "--error-exit-code", "7"]));
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            read_report(&fixture.join("inventory.json"))["units"],
            serde_json::json!([
                "tests::./example_spec.rb[1:2:1]",
                "tests::./example_spec.rb[1:2:2]"
            ])
        );
        if compact {
            assert_eq!(
                read_report(&fixture.join("native.json")),
                serde_json::json!(["./example_spec.rb[1:2:1]", "./example_spec.rb[1:2:2]"])
            );
        }
        let output = run(command.env("INVENTORY_LOAD_FAILURE", "1"));
        assert_eq!(output.status.code(), Some(7), "{output:?}");
        assert!(!fixture.join("inventory.json").exists());
        let output = run(command.args(["--error-exit-code", "0"]));
        assert!(!output.status.success(), "{output:?}");
        assert!(!fixture.join("inventory.json").exists());
        let output = run(adapter("rspec").args(["--", "--tag", "missing"]));
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            read_report(&fixture.join("inventory.json"))["units"],
            serde_json::json!([])
        );
        if compact {
            for bad in [
                r#"["example_spec.rb"]"#,
                r#"["--exclude-pattern=unused[1:1]"]"#,
                r#"["./example_spec.rb[1:2:1]","./example_spec.rb[1:2:1]"]"#,
            ] {
                let output = run(adapter("./malformed-runner").env("BAD_IDS", bad));
                assert!(!output.status.success(), "{output:?}");
                assert!(!fixture.join("inventory.json").exists());
            }
        }
    }
}

#[test]
fn minitest_adapter_times_each_file_and_keeps_failing_output() {
    let dir = tempfile::TempDir::new().unwrap();
    let adapter = dir.path().join("adapter.rb");
    std::fs::write(&adapter, runner_source("_ruby_minitest_adapter")).unwrap();
    std::fs::create_dir_all(dir.path().join("test")).unwrap();
    std::fs::write(dir.path().join("test/pass_test.rb"), "sleep 0.05\n").unwrap();
    std::fs::write(
        dir.path().join("test/fail_test.rb"),
        "warn \"Expected 2, got 3\"\nexit 1\n",
    )
    .unwrap();
    let results = dir.path().join("out/test_results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();

    let output = run(Command::new("ruby")
        .arg(&adapter)
        .arg("--struo-results")
        .arg(&results)
        .arg("--struo-native-results")
        .arg(dir.path().join("out/native.txt"))
        .args(["--struo-target", "pkg/tests"])
        .args(["--struo-source", "test/pass_test.rb"])
        .args(["--struo-source", "test/fail_test.rb"])
        .current_dir(dir.path()));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = read_report(&results);
    let passed = only_attempt(&report, "test/pass_test.rb");
    assert_eq!(passed["status"], "passed");
    assert!(passed["duration_ms"].as_u64().unwrap() >= 40, "{report}");
    assert!(passed.get("failure").is_none(), "{report}");
    let failed = only_attempt(&report, "test/fail_test.rb");
    assert_eq!(failed["status"], "failed");
    assert!(failed["duration_ms"].is_u64(), "{report}");
    assert_eq!(failed["failure"]["message"], "Expected 2, got 3");
}

#[test]
fn go_runner_reports_test2json_elapsed_and_output() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("runner.go"),
        runner_source("_go_test_runner_source"),
    )
    .unwrap();
    let runner = dir.path().join("runner");
    let build = run(Command::new("go")
        .args(["build", "-o"])
        .arg(&runner)
        .arg("runner.go")
        .env("GO111MODULE", "off")
        .current_dir(dir.path()));
    assert!(build.status.success(), "{build:?}");

    let binary = dir.path().join("pkg.test");
    write_executable(
        &binary,
        "#!/bin/sh\nprintf 'TestAdds\\nTestDivides\\nTestLater\\nTestNotReached\\n'\n",
    );
    let go = dir.path().join("fake-go");
    write_executable(
        &go,
        r#"#!/bin/sh
cat <<'JSON'
{"Action":"run","Test":"TestAdds"}
{"Action":"output","Test":"TestAdds","Output":"=== RUN   TestAdds\n"}
{"Action":"output","Test":"TestAdds","Output":"--- PASS: TestAdds (0.02s)\n"}
{"Action":"pass","Test":"TestAdds","Elapsed":0.021}
{"Action":"run","Test":"TestDivides"}
{"Action":"output","Test":"TestDivides","Output":"=== RUN   TestDivides\n"}
{"Action":"output","Test":"TestDivides","Output":"    math_test.go:9: expected 2, got 3\n"}
{"Action":"output","Test":"TestDivides","Output":"--- FAIL: TestDivides (0.00s)\n"}
{"Action":"fail","Test":"TestDivides","Elapsed":0.004}
{"Action":"output","Test":"TestLater","Output":"--- SKIP: TestLater (0.00s)\n"}
{"Action":"skip","Test":"TestLater","Elapsed":0}
{"Action":"output","Output":"FAIL\n"}
{"Action":"fail","Elapsed":0.03}
JSON
exit 1
"#,
    );
    let results = dir.path().join("out/test_results.json");

    let output = run(Command::new(&runner)
        .arg(&go)
        .arg("example.com/pkg")
        .arg(&binary)
        .arg(&results)
        .arg(dir.path().join("out/go-test.log"))
        .arg(dir.path().join("out/native.jsonl"))
        .arg("")
        .arg("pkg/tests")
        .arg("--")
        .current_dir(dir.path()));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = read_report(&results);
    assert_eq!(
        only_attempt(&report, "TestAdds"),
        &serde_json::json!({"status": "passed", "duration_ms": 21})
    );
    assert_eq!(
        only_attempt(&report, "TestDivides"),
        &serde_json::json!({"status": "failed", "duration_ms": 4, "failure": {"message": "    math_test.go:9: expected 2, got 3\n--- FAIL: TestDivides (0.00s)"}})
    );
    assert_eq!(
        only_attempt(&report, "TestLater"),
        &serde_json::json!({"status": "skipped"})
    );
}

#[test]
fn jvm_runner_times_each_test_method_and_reports_its_failure() {
    let dir = tempfile::TempDir::new().unwrap();
    let runner_dir = dir.path().join("runner");
    let classes = dir.path().join("classes");
    std::fs::create_dir_all(&runner_dir).unwrap();
    std::fs::create_dir_all(&classes).unwrap();
    std::fs::write(
        runner_dir.join("StruoJvmTestRunner.java"),
        runner_source("_jvm_test_runner_source"),
    )
    .unwrap();
    std::fs::write(
        classes.join("MathTest.java"),
        "public class MathTest {\n  public void testAdds() throws Exception { Thread.sleep(30); }\n  public void testDivides() { throw new AssertionError(\"expected 2, got 3\"); }\n}\n",
    )
    .unwrap();
    for (source, out) in [
        (runner_dir.join("StruoJvmTestRunner.java"), &runner_dir),
        (classes.join("MathTest.java"), &classes),
    ] {
        let compile = run(Command::new("javac").arg("-d").arg(out).arg(source));
        assert!(compile.status.success(), "{compile:?}");
    }
    let results = dir.path().join("out/test_results.json");
    let classpath = std::env::join_paths([&runner_dir, &classes]).unwrap();

    let output = run(Command::new("java")
        .arg("-cp")
        .arg(classpath)
        .arg("StruoJvmTestRunner")
        .arg(&classes)
        .arg(&results)
        .arg(dir.path().join("out/jvm.log"))
        .arg(dir.path().join("out/native.txt"))
        .args(["pkg/tests", "kotlin_jvm_test"]));

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = read_report(&results);
    let adds = only_attempt(&report, "testAdds");
    assert_eq!(adds["status"], "passed");
    assert!(adds["duration_ms"].as_u64().unwrap() >= 25, "{report}");
    assert!(adds.get("failure").is_none(), "{report}");
    let divides = only_attempt(&report, "testDivides");
    assert_eq!(divides["status"], "failed");
    assert!(divides["duration_ms"].is_u64(), "{report}");
    assert!(divides["failure"]["message"]
        .as_str()
        .unwrap()
        .starts_with("java.lang.AssertionError: expected 2, got 3"));
}
