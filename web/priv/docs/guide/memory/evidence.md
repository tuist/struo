# Explain a Build Cache Miss

If a build step ran when you expected Struo to reuse a result, compare its last two runs. Struo records whether each step used the cache and what went into the decision.

For builds and tests, you can often see which input changed. For scripts, you may only see that the inputs differ.

::: cards
- checkup_list [Explain a cache miss](/reference/cli/query/evidence): Look for changes that explain why a step ran again.

  Investigate one action's cache behavior in this project. Read https://struo.run/docs-markdown/guide/memory/evidence for exact steps and evidence fields.

  Ask which action to inspect, then compare its latest records and show status, cache, action_digest, and input_digest. Compare input_fingerprint entries when present; report when evidence cannot identify an input. If another run is needed, inspect the command and its dependencies first and run it only if it has local, repeatable effects. Make any input-change experiment in a disposable copy, not over my source files. Report exact commands and observed digests.

  Keep changes local. Do not deploy, publish, access remote execution, delete records, or commit.
:::

<!-- reference -->

## Run and query an action

This walkthrough uses `sort.sh` from the
[Scripts page](/guide/scripted/) and [`jq`](https://jqlang.org/) to read JSON. Give
the script a new input, so it has work to do:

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
`input_digest` changes when an input file changes, and `action_digest` changes when
anything that affects the result does.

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

Scripts and other `struo exec` commands have no target name. Find them in the JSON
output, where `subject.id` is the action's digest.

A script that runs only because another script `needs` it has no record of its own.
You see one record, for the script you started. To get a record for the other script,
run it directly.

## Find what changed

When a target runs again and you don't know why, compare its last two records. For
builds and tests, `input_fingerprint` lists what the action depended on, and each
entry has a category, a label, and a digest:

```sh
struo --format json query evidence cli:build | jq '.[-2:] | map(.input_fingerprint)'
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
