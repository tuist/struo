# What Ran

Struo keeps a record of the work it does, so you can look back after the terminal is closed. The record says what ran, whether it passed, and whether the result came from the [cache](/guide/concepts#cache). When a step runs again and you don't know why, two records tell you what was different.

## See what ran

```sh
struo query evidence
```

```text
evidence:
  site:build action_result passed cache=miss exit=0 action=84e28a9c…
```

Each line is one step from `struo build`, `test`, `run`, `lint` or `exec`. If nothing in
a target changed, Struo can reuse the whole target without adding a line, so check the
build summary for that run.

Records stay in the project's `.struo/` directory, on your computer. Deleting that
directory deletes them.

## Explain a cache miss

A cache miss means Struo couldn't reuse a saved result. To investigate an existing build, [filter by target](#filter-evidence-by-subject). To try one yourself, copy `sort.sh` from [Scripts](/guide/scripted/) into an empty directory. Run only this script there so the newest records belong to it. The queries use [`jq`](https://jqlang.org/) to read JSON.

Give the script a new input:

```sh
printf 'Sam\nAlex %s\n' "$(date +%s)" > names.txt
struo exec -- sh sort.sh
```

Look at the newest record:

```sh
struo --format json query evidence \
  | jq '.[-1] | {status, cache, action_digest, input_digest}'
```

```json
{
  "status": "passed",
  "cache": "miss",
  "action_digest": "92f2c27b…",
  "input_digest": "165ab14a…"
}
```

`cache` is `miss` because the script had to run. The two digests are fingerprints:
`input_digest` identifies the tracked input files and their contents, while
`action_digest` also accounts for the command and its settings. If the script
reads an undeclared file, changing it can leave both digests unchanged.

Run the script again without changing anything, then repeat the query:

```sh
struo exec -- sh sort.sh
struo --format json query evidence \
  | jq '.[-1] | {status, cache, action_digest, input_digest}'
```

The new record says `hit` and has the same digests, so Struo restored the earlier
result.

Now change the input, run the script, and compare the last two records:

```sh
printf 'Jo\n' >> names.txt
struo exec -- sh sort.sh
struo --format json query evidence \
  | jq '.[-2:] | map({status, cache, action_digest, input_digest})'
```

The latest record is a `miss` with different digests. The older one stays in the list
and describes the older files, so compare digests before you rely on an old result.

## Filter evidence by subject

Name a target to see only its records, or a target and a command:

```sh
struo query evidence cli
struo query evidence cli:test
```

Add `--status failed` to see failures, or `--limit 10` for the newest ten records.
Every option is in the
[`struo query evidence` reference](/reference/cli/query/evidence).

Scripts and other `struo exec` commands have no target name. Match `subject.id` to the `action=` value Struo printed for each run. Changing an input changes this ID, so filtering by the old ID alone can hide the miss.

A script that runs only because another script `needs` it has no record of its own.
You see one record, for the script you started. To get a record for the other script,
run it directly.

## Find what changed

When a target runs again and you don't know why, compare its last two records. For
builds and tests, `input_fingerprint` lists what the action depended on, and each
entry has a category, a label, and a digest:

```sh
struo --format json query evidence cli:build --limit 2 | jq 'map(.input_fingerprint)'
```

An entry with the same category and label but a different digest is what changed, such
as a source file, a dependency, a tool, or an environment variable. Variables appear as
`variable:<name>`. The record never shows their values or the command's arguments.
Records for `struo exec` commands may not have this list.

## Read a record

| Field | Meaning |
| --- | --- |
| `subject` | The target and command, or the digest of a `struo exec` command |
| `status` | `passed` or `failed` |
| `cache` | `hit`, `miss`, or `bypass` when the cache wasn't used |
| `exit_code` | The command's exit code |
| `action_digest`, `input_digest` | Fingerprints of the whole action and of its inputs |
| `input_fingerprint` | What the action depended on, for builds and tests |
| `stdout`, `stderr`, `outputs` | Digests of what the command printed and wrote |
| `created_at_unix_ms` | When Struo wrote the record |

`struo cache blob get <digest>` prints saved output, such as a record's `stdout`, while
it is still in the cache.

Coding agents get the same records from the
[`struo_query_evidence`](/reference/mcp/tools#struo_query_evidence) MCP tool.

## Next steps

- [Know Whether a Review Still Applies](/guide/memory/reviews): record a review
  together with the code it covered.
- [Key Concepts](/guide/concepts): see what counts as a cache hit.
- [Memory reference](/reference/memory/): see where records are stored.
