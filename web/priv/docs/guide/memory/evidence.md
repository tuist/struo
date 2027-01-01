# What ran

Struo keeps a record of the work it does, so you can look back after the terminal is closed. The record says what ran, whether it passed, and whether the result came from the [cache](/guide/concepts#cache). When a step runs again and you don't know why, two records tell you what was different.

## See what ran

```sh
struo query evidence
```

```text
evidence:
  site:build action_result passed cache=miss exit=0 action=84e28a9c…
```

Each line is a target or command you ran with `struo build`, `test`, `run`, `lint` or `exec`. Targets that Struo built along the way have no line of their own. If nothing in
a target changed, Struo can reuse the whole target without adding a line, so check the
build summary for that run.

The records are in `.struo/struo.sqlite`, inside the project. They stay on your computer, and
deleting `.struo/` deletes them. To read another project's records, pass its directory with
`-C`.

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

## Keep track of reviews

Tests aren't the only check worth recording. A person or an agent that reviews code also reaches a conclusion, and it can go out of date. Say an agent reviews `payments` on Monday. On Tuesday someone changes `ledger`, which `payments` uses. The review still looks current, but nobody has looked at the code as it is now.

You could throw away every review on every push. Struo can do better, because the graph says that `payments` depends on `ledger` and not on `search`. A change to `ledger` makes the review **stale**, and a change to `search` leaves it **fresh**, as long as `search` [gives its sources as a pattern](#what-a-review-covers). Struo doesn't judge whether the reviewer was right.

### Record a review

Write the findings as JSON, in a file outside the repository. Each needs a `severity` (`error`, `warning`, `note` or `none`) and a `message`:

```json
[
  {
    "severity": "warning",
    "rule_id": "error-handling",
    "message": "pay() ignores ledger failures",
    "location": { "path": "payments/src/lib.rs", "line": 12 }
  }
]
```

Commit your work, then record them against the target that was reviewed and say who reviewed it:

```sh
struo evidence record \
  --findings /tmp/review.json \
  --subject payments/payments \
  --concluded-by model:review-bot@3
```

```text
recorded 1 finding (open) by model:review-bot about payments/payments at 19eaf8175fbb, excluding 1 directory
```

`--concluded-by` takes a `tool`, a `model` or a `person`, such as `person:alice@example.com`. A version after `@` doesn't make it a different reviewer. A review with an `error` or `warning` is `open`, and any other is `clear`. You can also record the findings that `struo --format json lint <target>` prints.

Only the command line can record reviews. Agents can read them [over MCP](/reference/mcp/tools#struo_query_evidence).

### Find the stale ones

Before you merge, ask which reviews no longer match the latest commit:

```sh
struo query evidence --stale
```

```text
reviews:
  payments/payments by model:review-bot stale open (1 finding, caller) id=01a2943e-8e36-761a-9b4a-1bf704f529a1
      changed: ledger/src/lib.rs
```

Review `payments` again and record the new findings, which replace the old ones. Struo compares commits, so it doesn't see changes you haven't committed. A target without a review isn't listed, so an empty list doesn't mean that everything was reviewed.

Some reviews are listed as `unknown`, with the reason Struo couldn't tell. The command succeeds even when it lists reviews. To fail a CI job, run it with `--format json` and check that the list of groups is empty. The [command's reference](/reference/cli/query/evidence) shows how to ask about another commit or reviewer.

### What a review covers

A review of a target covers the whole repository except the source directories of targets it doesn't depend on. Lockfiles, build files and the root README count for every review, so a change to one makes all of them stale. When Struo isn't sure, it covers more.

To be left out of other reviews, a target has to give its sources as a pattern, such as `srcs = ["src/**/*.rs"]`. A list of files, including what `glob()` returns, is always covered.

Struo refuses to record a review if the checkout has uncommitted files, or if the target reads files outside the repository, because it couldn't tell when those change. Pass `--whole-tree` to cover the whole repository instead. In a partial clone you need Git 2.45 or later, and a submodule can't hold reviews.

### Bring reviews from CI

An agent that reviews in CI records its findings there. Export them in the job, upload the file, and import it into your checkout:

```sh
struo evidence export --since "$JOB_STARTED_AT" > reviews.jsonl
```

```sh
struo evidence import reviews.jsonl --from ci
struo query evidence --stale
```

`--from` is a label shown with each review. Importing the same file twice is safe, and if one record is damaged, nothing is imported. A review still counts after a rebase or squash merge, because Struo compares the contents of files.

::: warning Import only from a source you trust
Struo can't prove who made a review or when. Anyone who can produce a file you import can make a target look reviewed.
:::

## Read next

To get fewer misses in the first place, see [which edits make a build run again](/guide/local-execution/incremental-builds). To let an agent use these records, [connect it](/guide/harness).
