# Test kinds

A test kind runs any test tool and writes its results in one JSON format, so
`struo test` can report, select and split them. `struo query module-contract` returns
a complete `test_starter`, a matching `test_target_starter`, and a
`normalized_test_result_example`.

Declare the provider and the verb:

```starlark
providers = ["struo_test_info"]
verbs = [verb("test", ["default", "test_results", "logs"])]
```

When `ctx["verb"]` is `test`, declare the action that runs the tests. Return
`test_info` for every verb:

```starlark
{
    "schema": "struo.test_info.v1",
    "target": ctx["label"]["id"],
    "runner": {
        "type": "scripted",
        "display_name": "Script-backed test",
        "metadata": {},
    },
    "command": {"argv": argv, "env": {}, "cwd": "."},
    "outputs": {
        "results": results,
        "logs": [log],
        "native_results": [],
        "coverage": [],
    },
    "listing": {"supported": True, "strategy": "normalized_results"},
    "filtering": {"case_filtering": "runner_args"},
    "sharding": {"supported": True, "granularity": "file"},
    "retries": {"supported": False, "default_attempts": 1},
    "execution": {
        "cacheable": True,
        "timeout_ms": None,
        "run_from_workspace_root": True,
    },
    "labels": [],
    "metadata": {},
}
```

| Field | Declare |
| --- | --- |
| `filtering.case_filtering` | `"runner_args"` only when you pass every entry of `ctx["test"]["filters"]` to the tool exactly. Otherwise `"unsupported"` |
| `sharding.supported` | `True` only with exact filtering and separate output directories |
| `sharding.granularity` | `"file"` groups cases with the same `file` value, `"case"` makes one batch per case, and `"target"` keeps the target whole |

The target can also return `test_discovery_inputs`, a list of workspace-relative files
that can change which tests exist. Struo runs the whole target again before it splits
work when one changed. Without the field, all of `affected_inputs` count.

## Write the results

Write results, logs and other files below `_test_output_dir(ctx)`. It returns a
separate directory when `ctx["test"]["batch_id"]` is set, so batches do not overwrite
each other:

```json
{
  "schema": "struo.test_results.v1",
  "target": "tests/example",
  "runner": {"type": "scripted", "metadata": {}},
  "status": "passed",
  "summary": {
    "total": 1,
    "passed": 1,
    "failed": 0,
    "skipped": 0,
    "flaky": 0
  },
  "cases": [{
    "id": "tests/example::case-name",
    "name": "case-name",
    "suite": "tests/example",
    "status": "passed",
    "attempts": [{"status": "passed"}],
    "runner_metadata": {}
  }],
  "artifacts": {"logs": ["<declared-log>"], "native_results": []}
}
```

- A case's `id` is the target, `::` and a stable name. Parameterized cases need
  different names.
- When `ctx["test"]["filters"]` is not empty, report exactly those cases, each once,
  with a matching `summary.total`. Put setup errors in `runner.metadata` or
  `artifacts`, not in extra cases.
- When tests fail or the tool stops early, exit with a nonzero code and write a failed
  result if you can. Never report a crash as a pass. A nonzero exit always fails the
  target.
- A runner that only runs the whole target may leave the results out. It cannot then
  offer exact selection.
- Set `selection_supported` to `false` in the results when the cases you found cannot
  be selected one by one, for example because names repeat. Struo then runs the target
  as a whole. `true` adds nothing that `test_info` does not declare.

Struo checks the record before it accepts a batch. A malformed one fails the batch.

## List tests and select them by coverage

To list tests without running them, declare
`verb("test-discovery", ["test_inventory"])` and return `test_inventory`, the
workspace-relative path of this file:

```json
{"schema":"struo.test_inventory.v1","target":"tests","units":["opaque-unit-id"]}
```

The identifiers are unique and equal the case identifiers in the results. Collect
them from the test tool, not from an earlier report. Set `cacheable = False` when the
list depends on something you cannot declare. If collection fails, fail the action.

To let Struo select tests by the code they ran, also return `coverage_selection`:

```starlark
"coverage_selection": {
    "inputs": test_and_configuration_paths,
    "tool": collector_name,
    "tool_version": collector_version,
    "platform": platform,
    "configuration": collector_configuration,
    "test_sources": test_file_paths,  # optional
    "suite_separator": "::",           # optional
    "tracked_inputs": workspace_files, # optional
}
```

| Field | Meaning |
| --- | --- |
| `inputs` | Test sources, test data and configuration. A change starts a new history. Leave product sources out |
| `tool`, `tool_version`, `platform`, `configuration` | What measured the coverage. Include environment values that matter |
| `test_sources` | The target's test files. A change selects only the tests that ran the file. Report such a file with `is_test`, its hit lines and its `executable_lines` count |
| `suite_separator` | Splits a case name into suite and name at its last occurrence, for reports. Set the same value in `runner.metadata.suite_separator` |
| `tracked_inputs` | Files outside the target that can affect any test, such as a lockfile. They do not have to exist |

Measure each test alone, and report its own `coverage_evidence` and all measured
files in `coverage.files`. Never split the coverage of a whole suite among its tests.
If the tool can only run a group, use the group as one unit in the inventory,
the selection and the results.

`merge_test_coverage(target, inventory, results, output, *, partial = False)`
combines the files into one. `inventory` is the file above and `results` lists one
result file per test, with each test exactly once. The action is never cached.

- The evidence is complete when every test passed, and all used the same tool and
  measured the same files and lines. A skipped test makes it incomplete, and a failed
  test stays failed.
- Set `partial = True` for a selected run. It cannot replace the saved history.
- All input files together may have 16 MiB and must be in the workspace.

## Portable test runs

`struo query` can export a test plan that other workers run. To let a plan work where
tools are installed elsewhere, return `portable_test_configuration`:

```starlark
"portable_test_configuration": _portable_test_configuration(
    ctx,
    ["python"],
    {"python": python_version},
    env,
)
```

The arguments are the attributes that only say where a tool is, the tools' versions,
and the resolved environment, including inherited values. Every other attribute and
the source patterns are added. Do not leave out an attribute that changes behavior,
and declare test programs from the workspace as inputs. Without this field, a plan is
valid only for the exact same target and settings. See
[Replay saved plans](/guide/graph/test-sharding#replay-saved-plans-on-ci-workers).
