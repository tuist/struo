use std::fmt::Write as _;

use serde_json::Value;

use super::TestExecutionReport;

pub(crate) fn render_human(report: &TestExecutionReport) -> String {
    if report.plan.batches.is_empty() && !report.plan.selection.changed_paths.is_empty() {
        return "struo: no tests affected by the changed paths\n".to_string();
    }
    let passed = report
        .runs
        .iter()
        .filter(|run| run.get("success").and_then(Value::as_bool) == Some(true))
        .count();
    let mut output = format!(
        "struo: ran {} test batches across {} local workers, {} passed, {} failed, {} ms\n",
        report.runs.len(),
        report.schedule.workers,
        passed,
        report.runs.len().saturating_sub(passed),
        report.schedule.duration_ms,
    );
    let next_batches = report.next_plan.batches.len();
    if next_batches != report.runs.len() {
        let _ = writeln!(
            output,
            "the next run splits these tests into {next_batches} batches"
        );
    }
    for run in &report.runs {
        let target = run["target"].as_str().unwrap_or("unknown");
        if let Some(summary) = run.pointer("/results/summary") {
            let _ = writeln!(
                output,
                "  {target}: {} passed, {} failed, {} skipped ({} total)",
                summary["passed"], summary["failed"], summary["skipped"], summary["total"]
            );
        }
        if run["success"].as_bool() != Some(true) {
            output.push_str(&render_failed_tests(&run["results"]));
            if let Some(logs) = run
                .pointer("/results/artifacts/logs")
                .and_then(Value::as_array)
            {
                for log in logs.iter().filter_map(Value::as_str) {
                    let _ = writeln!(output, "  log: {log}");
                }
            } else if let Some(stderr) = run["stderr"].as_str() {
                for line in batch_error(stderr)
                    .lines()
                    .rev()
                    .take(12)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    let _ = writeln!(output, "  {line}");
                }
            }
        }
    }
    output
}

/// Each batch runs as its own process and reports a structured error, so read
/// the message out of it.
fn batch_error(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .find_map(|line| {
            let error = serde_json::from_str::<Value>(line).ok()?;
            error.pointer("/error/message")?.as_str().map(str::to_owned)
        })
        .unwrap_or_else(|| stderr.to_owned())
}

const MAX_FAILED_TESTS: usize = 10;
const MAX_FAILURE_LINES: usize = 8;

/// The tests that failed and what each one reported, or nothing when the
/// results name no failing test.
pub(crate) fn render_failed_tests(results: &Value) -> String {
    let failed = results["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|case| case["status"] == "failed")
        .collect::<Vec<_>>();
    let mut output = String::new();
    for case in failed.iter().take(MAX_FAILED_TESTS) {
        let name = case["name"].as_str().unwrap_or("unnamed test");
        match case["suite"].as_str().filter(|suite| !suite.is_empty()) {
            Some(suite) => writeln!(output, "  ✗ {suite} > {name}").ok(),
            None => writeln!(output, "  ✗ {name}").ok(),
        };
        let message = case["attempts"]
            .as_array()
            .and_then(|attempts| attempts.last())
            .and_then(|attempt| attempt["failure"]["message"].as_str())
            .unwrap_or_default();
        for line in message.lines().take(MAX_FAILURE_LINES) {
            let _ = writeln!(output, "      {line}");
        }
    }
    if failed.len() > MAX_FAILED_TESTS {
        let _ = writeln!(
            output,
            "  and {} more failed tests",
            failed.len() - MAX_FAILED_TESTS
        );
    }
    output
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn failed_tests_name_the_test_and_its_last_message() {
        let results = json!({"cases": [
            {"name": "adds", "suite": "math", "status": "passed", "attempts": []},
            {"name": "divides", "suite": "math", "status": "failed", "attempts": [
                {"failure": {"message": "first try"}},
                {"failure": {"message": "expected 2, got 3"}}
            ]}
        ]});
        assert_eq!(
            render_failed_tests(&results),
            "  ✗ math > divides\n      expected 2, got 3\n"
        );
        assert_eq!(render_failed_tests(&Value::Null), "");
        let error = json!({"error": {"message": "the runner\nis missing"}});
        assert_eq!(
            batch_error(&format!("log\n{error}\n")),
            "the runner\nis missing"
        );
        assert_eq!(batch_error("plain text"), "plain text");
    }
}
