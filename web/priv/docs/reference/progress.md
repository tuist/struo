# Progress File

Follow a running `struo build` or `struo test` from another program. Set
`STRUO_PROGRESS` to a file path, and Struo appends one JSON object per line: the
state of the run at that moment.

```sh
STRUO_PROGRESS=/tmp/progress.jsonl struo build app
```

Struo writes at most one line a second, only when something changed, and a final
line when the run ends. Read only the last complete line.
This one is wrapped here to fit the page:

```json
{"v":1,"command":"build","target":"app","state":"running",
 "planned":40,"done":12,"cached":9,"failed":0,"running":["lib"],
 "tests":{"passed":0,"failed":0,"skipped":0},"elapsed_ms":5321}
```

| Field | Meaning |
| --- | --- |
| `v` | Format version, `1`. A new version means a change older readers cannot interpret. |
| `command` | `build` or `test`. |
| `target` | The target the run was asked for. Empty for a scheduled `struo test` without one target. |
| `state` | `running`, `succeeded`, or `failed`. |
| `planned` | Targets in the run, including those the cache can answer, or test batches, the groups of tests that Struo runs at once, for a scheduled `struo test`. Zero until planning ends. |
| `done`, `cached`, `failed` | Finished targets or batches, and how many of them came from the cache or failed. |
| `running` | Up to five targets in progress. |
| `tests` | Test cases that passed, failed, and were skipped so far. |
| `elapsed_ms` | Time since the run started. |

Struo never fails a run because it cannot write the file. Commands that run
several targets one after another, such as `struo build` without a target, start
a new snapshot sequence for each target in the same file.

## Read next

- [Connect your agent](/guide/harness): let an agent run builds and tests.
- [Live run event protocol](/reference/events): send every event of a run to a
  server.
