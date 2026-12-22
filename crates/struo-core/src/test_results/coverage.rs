use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use super::{validate_test_results, TEST_RESULTS_SCHEMA};

mod counters;

pub fn merge_test_coverage(
    target: &str,
    inventory: &Value,
    observations: impl IntoIterator<Item = Result<Value>>,
    partial: bool,
) -> Result<Value> {
    ensure!(
        inventory["schema"] == "struo.test_inventory.v1" && inventory["target"] == target,
        "incompatible coverage inventory"
    );
    let listed = inventory["units"]
        .as_array()
        .context("missing inventory units")?;
    let units = listed
        .iter()
        .map(|unit| {
            unit.as_str()
                .filter(|unit| !unit.is_empty())
                .context("invalid inventory unit")
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        units.len() == listed.len(),
        "duplicate coverage inventory units"
    );
    let mut cases = BTreeMap::new();
    let mut counters = counters::Counters::default();
    counters.declare_functions(&inventory["functions"])?;
    let mut artifacts = BTreeMap::<String, BTreeSet<String>>::new();
    let mut runner = json!({"type":"isolated", "metadata":{}});
    let mut complete = !partial && !units.is_empty();
    let mut passed = true;
    for observation in observations {
        let observation = observation?;
        validate_test_results(&observation, target)?;
        let observed = observation["cases"]
            .as_array()
            .context("missing observed cases")?;
        ensure!(
            observed.len() == 1,
            "coverage requires one exact unit per observation"
        );
        let case = &observed[0];
        let unit = case["id"].as_str().context("missing observed unit")?;
        ensure!(units.contains(unit), "coverage observed an unknown unit");
        ensure!(
            cases.insert(unit.to_owned(), case.clone()).is_none(),
            "duplicate coverage observation"
        );
        passed &= observation["status"] == "passed"
            && matches!(case["status"].as_str(), Some("passed" | "skipped"));
        let skipped = case["status"] == "skipped";
        complete &= observation["status"] == "passed" && (skipped || case["status"] == "passed");
        if cases.len() == 1 {
            runner = observation["runner"].clone();
        }
        for kind in ["logs", "native_results", "coverage"] {
            if let Some(values) = observation["artifacts"][kind].as_array() {
                for path in values {
                    artifacts
                        .entry(kind.into())
                        .or_default()
                        .insert(path.as_str().context("invalid artifact")?.into());
                }
            }
        }
        // A test that did not run, or that its collector could not follow, such
        // as one that starts processes, gets no evidence: Tuist runs a test it
        // has no evidence for, so the others stay selectable.
        if observation["coverage"]["partial"] == false {
            if skipped {
                counters.unmeasured(&observation["coverage"]);
            } else {
                complete &= counters.observe(
                    target,
                    unit,
                    observation["runner"]["metadata"]["suite_separator"].as_str(),
                    &observation["coverage"],
                )?;
            }
        }
    }
    complete &= units.iter().all(|unit| cases.contains_key(*unit));
    passed &= units.iter().all(|unit| cases.contains_key(*unit));
    let passed_cases = cases
        .values()
        .filter(|case| case["status"] == "passed")
        .count();
    let skipped = cases
        .values()
        .filter(|case| case["status"] == "skipped")
        .count();
    let total = cases.len();
    let mut result = json!({"schema":TEST_RESULTS_SCHEMA, "target":target, "runner":runner,
        "status":if passed {"passed"} else {"failed"},
        "summary":{"total":total,"passed":passed_cases,"failed":total-passed_cases-skipped,"skipped":skipped,"flaky":0},
        "cases":cases.into_values().collect::<Vec<_>>(),
        "artifacts":{"logs":artifacts.remove("logs").unwrap_or_default(),"native_results":artifacts.remove("native_results").unwrap_or_default(),"coverage":artifacts.remove("coverage").unwrap_or_default()},
    });
    complete &= counters.attributed();
    counters.finish(target, complete, &mut result);
    validate_test_results(&result, target)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(unit: &str, counts: [u64; 2]) -> Value {
        json!({"schema":TEST_RESULTS_SCHEMA,"target":"suite","runner":{"type":"native","metadata":{}},
            "status":"passed","summary":{"total":1,"passed":1,"failed":0,"skipped":0,"flaky":0},
            "cases":[{"id":unit,"name":unit,"suite":"native-suite","status":"passed","attempts":[{"status":"passed"}],"runner_metadata":{}}],
            "artifacts":{"logs":[],"native_results":[]},
            "coverage":{"tool":"collector","tool_version":"4","platform":"host","partial":false,
                "files":[{"path":"product.txt","line_numbers":[3,9],"execution_counts":counts},
                         {"path":"zero.txt","line_numbers":[7],"execution_counts":[0]}]}})
    }

    #[test]
    fn attributes_only_isolated_positive_hits_and_preserves_zero_hit_universe() {
        let inventory =
            json!({"schema":"struo.test_inventory.v1","target":"suite","units":["a","b"]});
        let result = merge_test_coverage(
            "suite",
            &inventory,
            [Ok(observation("b", [0, 0])), Ok(observation("a", [2, 5]))],
            false,
        )
        .unwrap();
        assert_eq!(result["coverage"]["partial"], false);
        assert_eq!(
            result["coverage"]["files"][0]["execution_counts"],
            json!([2, 5])
        );
        assert_eq!(result["coverage"]["files"][1]["covered_lines"], 0);
        assert_eq!(result["coverage_evidence"]["paths"], json!(["product.txt"]));
        assert_eq!(result["coverage_evidence"]["scopes"][0]["files"], json!([]));
        assert_eq!(result["coverage_evidence"]["scopes"][1]["name"], "a");
    }

    #[test]
    fn test_files_join_the_evidence_of_the_tests_that_ran_them_without_lines() {
        let inventory =
            json!({"schema":"struo.test_inventory.v1","target":"suite","units":["a","b"]});
        // A test reports only the test-file lines it hit.
        let with_test_file = |unit: &str, counts: [u64; 2], test_lines: Option<u64>| {
            let mut value = observation(unit, counts);
            if let Some(line) = test_lines {
                value["coverage"]["files"].as_array_mut().unwrap().push(json!(
                    {"path":"src/tests.rs","is_test":true,"executable_lines":2,"line_numbers":[line],"execution_counts":[3]}
                ));
            }
            value
        };
        let result = merge_test_coverage(
            "suite",
            &inventory,
            [
                Ok(with_test_file("a", [2, 0], None)),
                Ok(with_test_file("b", [0, 0], Some(4))),
            ],
            false,
        )
        .unwrap();
        let evidence = &result["coverage_evidence"];
        assert_eq!(evidence["status"], "collected");
        assert_eq!(evidence["paths"], json!(["product.txt", "src/tests.rs"]));
        assert_eq!(evidence["scopes"][0]["files"], json!([0]));
        assert_eq!(evidence["scopes"][1]["files"], json!([1]));
        let files = result["coverage"]["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[2]["path"], "src/tests.rs");
        assert_eq!(files[2]["is_test"], true);
        assert_eq!(files[2]["covered_lines"], 1);
        assert_eq!(files[2]["executable_lines"], 2);
        assert_eq!(files[2]["line_numbers"], json!([]));
        assert!(files[..2].iter().all(|file| file.get("is_test").is_none()));
    }

    #[test]
    fn unmeasured_tests_get_no_evidence_without_losing_the_others() {
        let inventory =
            json!({"schema":"struo.test_inventory.v1","target":"suite","units":["a","b","c"]});
        let mut partial = observation("b", [9, 9]);
        partial["coverage"]["partial"] = json!(true);
        let mut skipped = observation("c", [0, 0]);
        skipped["cases"][0]["status"] = json!("skipped");
        skipped["cases"][0]["attempts"][0]["status"] = json!("skipped");
        skipped["summary"] = json!({"total":1,"passed":0,"failed":0,"skipped":1,"flaky":0});
        let result = merge_test_coverage(
            "suite",
            &inventory,
            [
                Ok(observation("a", [0, 3])),
                Ok(partial.clone()),
                Ok(skipped),
            ],
            false,
        )
        .unwrap();
        assert_eq!(result["status"], "passed");
        assert_eq!(result["coverage"]["partial"], false);
        assert_eq!(result["coverage_evidence"]["status"], "collected");
        let scopes = result["coverage_evidence"]["scopes"].as_array().unwrap();
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0]["name"], "a");
        assert_eq!(
            result["coverage"]["files"][0]["execution_counts"],
            json!([0, 3])
        );

        // A collector that could follow no test has nothing to select from.
        let inventory = json!({"schema":"struo.test_inventory.v1","target":"suite","units":["b"]});
        let result = merge_test_coverage("suite", &inventory, [Ok(partial)], false).unwrap();
        assert_eq!(result["status"], "passed");
        assert_eq!(result["coverage_evidence"]["status"], "failed");
    }

    #[test]
    fn incomplete_inventory_instrumentation_or_execution_cannot_establish_a_checkpoint() {
        let inventory =
            json!({"schema":"struo.test_inventory.v1","target":"suite","units":["a","b"]});
        for mode in ["missing", "instrumentation", "failed", "partial"] {
            let mut second = observation("b", [1, 0]);
            if mode == "instrumentation" {
                second["coverage"]["files"].as_array_mut().unwrap().pop();
            }
            if mode == "failed" {
                second["status"] = json!("failed");
                second["cases"][0]["status"] = json!("failed");
            }
            let mut observations = vec![Ok(observation("a", [0, 3]))];
            if mode != "missing" {
                observations.push(Ok(second));
            }
            let result =
                merge_test_coverage("suite", &inventory, observations, mode == "partial").unwrap();
            assert_eq!(result["coverage"]["partial"], true, "{mode}");
            assert_eq!(result["coverage_evidence"]["scopes"], json!([]), "{mode}");
        }
        let duplicate = merge_test_coverage(
            "suite",
            &inventory,
            [Ok(observation("a", [1, 0])), Ok(observation("a", [0, 1]))],
            false,
        );
        assert!(duplicate.is_err());
        let mut aggregate = observation("a", [1, 0]);
        aggregate["cases"]
            .as_array_mut()
            .unwrap()
            .push(observation("b", [0, 1])["cases"][0].clone());
        assert!(merge_test_coverage("suite", &inventory, [Ok(aggregate)], false).is_err());
    }
}
