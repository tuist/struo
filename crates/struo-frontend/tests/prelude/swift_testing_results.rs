use super::{apple_prelude_source, eval_prelude_source_to_repr, eval_prelude_string_function};

/// Reading a declaration proves a case exists, never that it ran or how it
/// ended. Source can compile away behind a condition and a runner can filter
/// or never reach a case, so a listing derived from sources reports no
/// verdict, and the counts it summarizes stay at zero.
#[cfg(unix)]
#[test]
fn a_listing_taken_from_sources_reports_no_verdict() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift"], "cases.jsonl", "tests/Bundle", "swift_testing")"#,
    )
    .unwrap();

    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        "import Testing\nstruct MathSuite {\n  @Test func addsNumbers() {}\n}\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("run.log"), "").unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "status=0\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
        ))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}\n{script}");

    let results = std::fs::read_to_string(dir.path().join("results.json")).unwrap();
    assert!(
        results.contains(r#""id":"tests/Bundle::MathSuite/addsNumbers""#),
        "{results}"
    );
    assert!(results.contains(r#""status":"unknown""#), "{results}");
    assert!(
        results.contains(r#""summary":{"total":1,"passed":0,"failed":0,"skipped":0,"flaky":0}"#),
        "a listing must not credit itself with outcomes: {results}"
    );
    assert!(
        results.contains(r#""status":"passed""#),
        "the run's own outcome is known: {results}"
    );
}

#[cfg(unix)]
#[test]
fn native_test_output_supplies_case_verdicts_and_durations() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift"], "cases.jsonl", "tests/Bundle", "swift_testing")"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        r#"import XCTest
class ParserTests: XCTestCase {
  final class Helper { let braces = "}" }
  func testKnown() {
    struct LocalError: Error {}
    // struct NotASuite { func testNotACase() {}
  }
  func testNotReached() {}
}
struct SwiftSuite {
  @Test func computes() {}
}
struct OtherSuite {
  @Test
  func computes() {}
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("run.log"),
        "Test Case '-[Bundle.ParserTests testKnown]' passed (0.125 seconds).\n◇ Suite SwiftSuite started.\n✘ Test computes() failed after 0.250 seconds.\n✔ Suite SwiftSuite passed after 0.250 seconds.\n◇ Suite OtherSuite started.\n✔ Test computes() passed after 0.040 seconds.\n✔ Suite OtherSuite passed after 0.040 seconds.\n✔ Test generated() passed after 0.010 seconds.\n✔ Test run with 4 tests passed after 0.010 seconds.\n",
    )
    .unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "status=1\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
        ))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}\n{script}");
    let results: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap()).unwrap();
    assert_eq!(results["status"], "failed");
    assert_eq!(results["summary"]["total"], 5);
    assert_eq!(results["summary"]["passed"], 3, "{results}");
    assert_eq!(results["summary"]["failed"], 1);
    let cases = results["cases"].as_array().unwrap();
    let named = |name: &str| cases.iter().find(|case| case["name"] == name).unwrap();
    assert_eq!(named("testKnown")["status"], "passed");
    assert_eq!(named("testKnown")["suite"], "ParserTests");
    assert_eq!(named("testKnown")["attempts"][0]["duration_ms"], 125);
    assert_eq!(named("testNotReached")["status"], "unknown");
    assert_eq!(named("testNotReached")["suite"], "ParserTests");
    assert_eq!(
        cases
            .iter()
            .find(|case| case["suite"] == "SwiftSuite" && case["name"] == "computes")
            .unwrap()["status"],
        "failed"
    );
    assert_eq!(
        cases
            .iter()
            .find(|case| case["suite"] == "OtherSuite" && case["name"] == "computes")
            .unwrap()["status"],
        "passed"
    );
    assert_eq!(named("generated")["status"], "passed");
}

#[cfg(unix)]
#[test]
fn complete_xctest_results_override_conditional_source_declarations() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift"], "cases.jsonl", "tests/Bundle", "xctest")"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        "class Suite: XCTestCase {\nfunc testRuns() {}\n#if canImport(UIKit)\nfunc testIOSOnly() {}\n#endif\n}\n",
    )
    .unwrap();
    for (summary, total) in [
        (
            "Test Suite 'All tests' passed at now.\n Executed 1 test, with 0 failures\n",
            1,
        ),
        (
            "Test Suite 'Selected tests' passed at now.\n Executed 1 test, with 0 failures\n",
            1,
        ),
        (
            "Test Suite 'All tests' passed at now.\n Executed 2 tests, with 0 failures\n",
            2,
        ),
        (
            "Test Suite 'All tests' passed at now.\n Executed 0 tests, with 0 failures\n",
            2,
        ),
        (
            "Test Suite 'All tests' failed at now.\n Executed 1 test, with 1 failure\n",
            1,
        ),
        (
            "Test Suite 'Selected tests' failed at now.\n Executed 1 test, with 1 failure\n",
            1,
        ),
        ("", 2),
    ] {
        let status = if summary.contains("failed at") {
            "failed"
        } else {
            "passed"
        };
        std::fs::write(
            dir.path().join("run.log"),
            format!("Test Case '-[Bundle.Suite testRuns]' {status} (0.125 seconds).\n{summary}"),
        )
        .unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "status={}\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}",
                u8::from(status == "failed")
            ))
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let results: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap())
                .unwrap();
        assert_eq!(results["summary"]["total"], total, "{results}");
        assert_eq!(results["status"], status);
        assert_eq!(results["summary"]["passed"], u8::from(status == "passed"));
        assert_eq!(results["summary"]["failed"], u8::from(status == "failed"));
        assert_eq!(results["cases"][0]["status"], status);
        struo_foundation::validate_test_results(&results, "tests/Bundle").unwrap();
        if total == 2 {
            assert_eq!(results["cases"][1]["status"], "unknown");
        }
    }
}

#[cfg(unix)]
#[test]
fn mixed_native_inventory_requires_both_frameworks_and_preserves_suite_skips() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift"], "cases.jsonl", "tests/Bundle", "swift_testing")"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        "class Legacy: XCTestCase {\nfunc testLegacy() {}\n}\n@Test(\"Work skipped.\", .disabled()) func directSkip() {}\nstruct DisabledSuite {\n@Test func notObserved() {}\n}\n",
    )
    .unwrap();
    for (xctest_count, suite_count, skipped_suite, expected) in [
        (1, "", "", 2),
        (1, " in 1 suite", "", 2),
        (0, " in 1 suite", "", 3),
        (1, " in 1 suite", "↷ Suite DisabledSuite skipped.\n", 3),
    ] {
        let direct_skip = if suite_count.is_empty() {
            "↷ Test directSkip() skipped: \"Expected \" skipped: \" operation passed after 0.010 seconds.\non the second line\""
        } else {
            r#"↷ Test "Work skipped." skipped: "opted out""#
        };
        std::fs::write(
            dir.path().join("run.log"),
            format!("Test Case '-[Bundle.Legacy testLegacy]' passed (0.010 seconds).\nTest Suite 'All tests' passed at now.\n Executed {xctest_count} tests, with 0 failures\n{direct_skip}\n↷ Test `reads cached data`() skipped.\n↷ Test probe(`cache key`:) skipped.\n✘ Test \"Say \"go\" skipped. now\" failed after 0.010 seconds with 1 issue.\n{skipped_suite}✘ Test run with 4 tests{suite_count} failed after 0.020 seconds.\n"),
        )
        .unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "status=1\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
            ))
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let results: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap())
                .unwrap();
        assert_eq!(results["summary"]["total"], expected + 3, "{results}");
        assert_eq!(results["summary"]["failed"], 1, "{results}");
        assert_eq!(results["summary"]["skipped"], 3, "{results}");
        assert_eq!(
            results["cases"][1]["id"], "tests/Bundle::Suite/directSkip",
            "{results}"
        );
        assert_eq!(results["cases"][1]["status"], "skipped", "{results}");
        assert_eq!(
            results["cases"][expected]["name"], "`reads cached data`",
            "{results}"
        );
        assert_eq!(results["cases"][expected + 1]["name"], "probe", "{results}");
        assert_eq!(
            results["cases"][expected + 2]["name"],
            "\"Say \"go\" skipped. now\"",
            "{results}"
        );
        if expected == 3 {
            assert_eq!(results["cases"][2]["status"], "unknown", "{results}");
        }
    }
}

#[cfg(unix)]
#[test]
fn generated_tests_remain_unknown_when_only_xctest_finishes() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Generated.swift"], "cases.jsonl", "tests/Bundle", "swift_testing", generated = True)"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Generated.swift"),
        "import Testing\n@Test func pending() {}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("run.log"),
        "Test Suite 'All tests' passed at now.\n Executed 0 tests, with 0 failures\n",
    )
    .unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "status=1\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
        ))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let results: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap()).unwrap();
    assert_eq!(results["cases"][0]["name"], "pending", "{results}");
    assert_eq!(results["cases"][0]["status"], "unknown");
}

/// Only the `XCTest` host runs `XCTest` cases, so a bundle that has any is left
/// to it. A bundle without them is free to run through the testing library's own
/// entry point, which reports every test and what became of it.
#[test]
fn a_bundle_holding_xctest_cases_stays_with_the_xctest_host() {
    let result = eval_prelude_source_to_repr(format!(
        "{}\n{}",
        apple_prelude_source(),
        r##"
sources = {
    "/ws/Suite.swift": "import Testing\n@Test func a() {}\n",
    "/ws/Legacy.swift": "import XCTest\nclass Legacy: XCTestCase {}\n",
    "/ws/Escaped.swift": "import Testing; import `XCTest`\n",
    "/ws/Split.swift": "import Testing\nimport\nXCTest\n",
    "/ws/Scoped.swift": "import class XCTest.XCTestCase\n",
    "/ws/Comment.swift": "import /* tests */ XCTest\n",
    "/ws/Display.swift": "import Testing\n@Test(\"import `XCTest`\") func example() {}\n",
    "/ws/Overlay.swift": "import XCTestSupport\n",
    "/ws/EscapedOverlay.swift": "\ufeffimport `XCTestSupport`\n",
    "/ws/SplitOverlay.swift": "// header\rimport\rXCTestSupport\r",
    "/ws/Bridge.m": "#import <XCTest/XCTest.h>\n",
}
def workspace_root():
    return "/ws"
def host_file_exists(path):
    return path in sources
def host_file_read(path):
    return sources[path]
result = repr([
    _apple_sources_import_xctest(["Suite.swift"]),
    _apple_sources_import_xctest(["Suite.swift", "Legacy.swift"]),
    _apple_sources_import_xctest(["Escaped.swift"]),
    _apple_sources_import_xctest(["Split.swift"]),
    _apple_sources_import_xctest(["Scoped.swift"]),
    _apple_sources_import_xctest(["Comment.swift"]),
    _apple_sources_import_xctest(["Display.swift"]),
    _apple_sources_import_xctest(["Overlay.swift"]),
    _apple_sources_import_xctest(["EscapedOverlay.swift"]),
    _apple_sources_import_xctest(["SplitOverlay.swift"]),
    _apple_sources_import_xctest(["Bridge.m"]),
    _apple_sources_import_xctest(["Missing.swift"]),
    _apple_swift_testing_filter("MathSuite/addsNumbers"),
    _apple_swift_testing_helper("/Toolchains/absent.xctoolchain/usr/bin/swiftc"),
])
"##
    ))
    .unwrap();

    assert_eq!(
        result,
        r#"[False, True, True, True, True, True, False, True, True, True, True, False, "MathSuite/addsNumbers\\(", ""]"#
    );
}

/// The testing library's event stream is the record of what ran. Compile the
/// reporting half of the generated entry point on its own and feed it a stream
/// to confirm the normalized results follow the stream rather than the exit
/// status: a known issue is not a failure, an unreached test claims no pass,
/// and a recorded failure is reported as one.
#[cfg(target_os = "macos")]
#[test]
fn normalized_results_follow_the_event_stream() {
    let source =
        eval_prelude_string_function("_apple_swift_testing_entry_point_source", "()").unwrap();
    let reporting = source
        .split_once("@main")
        .expect("the generated source declares an entry point")
        .0
        .to_string();

    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("Report.swift"), &reporting).unwrap();
    std::fs::write(
        dir.path().join("main.swift"),
        "StruoTestReport.write(exitCode: 0)\n",
    )
    .unwrap();

    std::fs::write(dir.path().join("events.jsonl"), event_stream()).unwrap();

    let compiled = std::process::Command::new("xcrun")
        .args([
            "swiftc",
            "-Onone",
            "-o",
            "report",
            "Report.swift",
            "main.swift",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let run = std::process::Command::new("./report")
        .current_dir(dir.path())
        .env("STRUO_TEST_RESULTS", "results.json")
        .env("STRUO_TEST_EVENT_STREAM", "events.jsonl")
        .env("STRUO_TEST_TARGET", "tests/Bundle")
        .env("STRUO_TEST_LOG", "run.log")
        .env("STRUO_TEST_NATIVE_RESULTS", "native.txt")
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");

    let results = std::fs::read_to_string(dir.path().join("results.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&results).unwrap();
    assert_eq!(parsed["status"], "failed", "{results}");
    assert_eq!(parsed["summary"]["total"], 4, "{results}");
    assert_eq!(
        parsed["summary"]["passed"], 2,
        "a known issue is not a failure: {results}"
    );
    assert_eq!(parsed["summary"]["failed"], 1, "{results}");
    assert_eq!(
        parsed["summary"]["skipped"], 1,
        "a test the run never reached claims no pass: {results}"
    );
    let by_name = |name: &str| {
        parsed["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from {results}"))
            .clone()
    };
    assert_eq!(by_name("passes")["status"], "passed");
    assert_eq!(by_name("failsForReal")["status"], "failed");
    assert_eq!(by_name("hasKnownIssue")["status"], "passed");
    assert_eq!(by_name("neverRuns")["status"], "skipped");
    assert_eq!(by_name("passes")["id"], "tests/Bundle::Suite/passes");
    assert_eq!(by_name("passes")["suite"], "Suite");
}

/// One run's worth of records, in the shape the testing library writes them:
/// a test that passes, one that records a real failure, one whose only issue
/// the test itself marks as known, and one the run never reaches.
#[cfg(target_os = "macos")]
fn event_stream() -> String {
    let suite = r#"{"kind":"test","payload":{"kind":"suite","id":"M.Suite","name":"Suite","sourceLocation":{"_filePath":"Tests/Suite.swift","line":1,"column":1}},"version":0}"#;
    let test = |name: &str| {
        format!(
            r#"{{"kind":"test","payload":{{"kind":"function","id":"M.Suite/{name}()/Tests/Suite.swift:2:3","name":"{name}()","isParameterized":false,"sourceLocation":{{"_filePath":"Tests/Suite.swift","line":2,"column":3}}}},"version":0}}"#
        )
    };
    let event = |kind: &str, name: &str, extra: &str| {
        format!(
            r#"{{"kind":"event","payload":{{"kind":"{kind}","testID":"M.Suite/{name}()/Tests/Suite.swift:2:3","messages":[]{extra}}},"version":0}}"#
        )
    };
    [
        suite.to_string(),
        test("passes"),
        test("failsForReal"),
        test("hasKnownIssue"),
        test("neverRuns"),
        event("testStarted", "passes", ""),
        event("testEnded", "passes", ""),
        event("testStarted", "failsForReal", ""),
        event(
            "issueRecorded",
            "failsForReal",
            r#","issue":{"isKnown":false,"isFailure":true,"severity":"error"}"#,
        ),
        event("testEnded", "failsForReal", ""),
        event("testStarted", "hasKnownIssue", ""),
        event(
            "issueRecorded",
            "hasKnownIssue",
            r#","issue":{"isKnown":true,"isFailure":true,"severity":"error"}"#,
        ),
        event("testEnded", "hasKnownIssue", ""),
    ]
    .join("\n")
}

/// Swift Testing reports a test by its display name when `@Test` gives one,
/// so the verdict must land on the function the sources declare rather than
/// on an unknown extra case.
#[cfg(unix)]
#[test]
fn swift_testing_display_names_resolve_to_declared_functions() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift"], "cases.jsonl", "tests/Bundle", "swift_testing")"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        r#"import Testing
struct TitleSuite {
  @Test("Title is returned for each supported type", arguments: [1, 2])
  func titleIsReturned(value: Int) {}
  @Test(.tags(.fast)) func tagged() {}
  @Test func plain() {}
  @Test("Login Suite works") func login() {}
  @Test(arguments: [2, 3]) func primes(n: Int) {}
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("run.log"),
        "◇ Suite TitleSuite started.\n✔ Test \"Title is returned for each supported type\" with 2 test cases passed after 0.020 seconds.\n✔ Test tagged() passed after 0.010 seconds.\n✘ Test plain() failed after 0.030 seconds.\n✔ Test \"Login Suite works\" passed after 0.010 seconds.\n✔ Test primes(n:) with 2 test cases passed after 0.010 seconds.\n✘ Suite TitleSuite failed after 0.080 seconds.\n✘ Test run with 5 tests failed after 0.080 seconds.\n",
    )
    .unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "status=1\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
        ))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}\n{script}");
    let results: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap()).unwrap();
    let cases = results["cases"].as_array().unwrap();
    let named = |name: &str| cases.iter().find(|case| case["name"] == name).unwrap();
    assert_eq!(named("titleIsReturned")["status"], "passed", "{results}");
    assert_eq!(named("titleIsReturned")["suite"], "TitleSuite");
    assert_eq!(named("tagged")["status"], "passed");
    assert_eq!(named("plain")["status"], "failed");
    assert_eq!(named("login")["status"], "passed", "{results}");
    assert_eq!(named("primes")["status"], "passed", "{results}");
    assert_eq!(results["summary"]["total"], 5, "{results}");
    assert_eq!(results["summary"]["passed"], 4);
}

#[cfg(unix)]
#[test]
fn shared_selectors_use_observed_titles_and_keep_failures() {
    let script = eval_prelude_string_function(
        "_apple_test_report_script",
        r#"(["Suite.swift", "Strings.swift"], "cases.jsonl", "tests/Bundle", "swift_testing")"#,
    )
    .unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("Suite.swift"),
        r#"import Testing
struct Suite {
  #if os(Other)
  @Test("Inactive title") func conditional(value: Int) {}
  #else
  @Test func conditional(value: Int) {}
  #endif
  @Test func bare(integer: Int) {}
  @Test("Shared title") func sameTitle() {}
  @Test("Integer overload") func overload(value: Int) {}
  @Test func uncompiled() {}
}
class Legacy: XCTestCase {
  func testSame() {}
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("Strings.swift"),
        "extension Suite {\n@Test func bare(string: String) {}\n@Test(\"Shared title\") func sameTitle() {}\n@Test(\"String overload\") func overload(value: String) {}\n}\nextension Legacy {\nfunc testSame() {}\n}\n",
    )
    .unwrap();
    let failed = "✘ Test \"Integer overload\" failed after 0.020 seconds.\n";
    let passed = "✔ Test \"String overload\" passed after 0.030 seconds.\n";
    for (first, second) in [(failed, passed), (passed, failed)] {
        std::fs::write(
            dir.path().join("run.log"),
            format!("Test Case '-[Bundle.Legacy testSame]' passed (0.010 seconds).\nTest Suite 'All tests' passed at now.\n Executed 1 test, with 0 failures\n◇ Suite Suite started.\n✔ Test conditional(value:) passed after 0.010 seconds.\n✔ Test \"Shared title\" passed after 0.010 seconds.\n✘ Test bare(integer:) failed after 0.040 seconds.\n✔ Test bare(string:) passed after 0.010 seconds.\n{first}{second}✘ Test run with 6 tests failed after 0.040 seconds.\n"),
        )
        .unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "status=1\nlog=run.log\nnative_results=native.txt\nresults=results.json\n{script}"
            ))
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let results: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("results.json")).unwrap())
                .unwrap();
        struo_foundation::validate_test_results(&results, "tests/Bundle").unwrap();
        assert_eq!(results["summary"]["total"], 5, "{results}");
        assert_eq!(results["summary"]["failed"], 2, "{results}");
        let cases = results["cases"].as_array().unwrap();
        let named = |name: &str| cases.iter().find(|case| case["name"] == name).unwrap();
        for name in ["bare", "sameTitle", "testSame"] {
            assert!(named(name).get("file").is_none(), "{}", named(name));
        }
        assert_eq!(
            named("sameTitle")["runner_metadata"]["display_name"],
            "Shared title"
        );
        assert_eq!(named("overload")["file"], "Suite.swift", "{results}");
        assert_eq!(named("overload")["attempts"][0]["duration_ms"], 20);
        for name in ["bare", "conditional", "overload"] {
            let case = named(name);
            assert!(
                case["runner_metadata"].get("display_name").is_none(),
                "{case}"
            );
        }
    }
}
