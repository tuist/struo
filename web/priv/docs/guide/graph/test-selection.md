# Choose Which Tests Run

On a large project, run only the tests a change can affect, and split them across
several CI jobs. Start here once running every test takes too long.

You may not need this. Struo already skips a test whose files haven't changed, as
long as it can find the earlier result. Selection helps with tests that can't be
cached, and avoids checking each target.

## Plan affected tests before running

Pass the files that changed. Struo follows the build graph from those files to
every test that depends on them:

```sh
struo query test-plan --changed-path src/library.rs
```

This lists the tests without running them. To run them:

```sh
struo test --changed-path src/library.rs
```

Repeat `--changed-path` for more files. In a pull request, take the list from
Git:

```sh
struo test $(git diff --name-only origin/main...HEAD | sed 's/^/--changed-path=/')
```

File names with spaces need a safer way to build the list.

If Struo can't tell what a file affects, it runs the tests rather than skipping
them. You may see more tests than you expected, but not fewer. That depends on
your targets listing the files they read, so keep a full `struo test --all` on a
schedule or on your main branch.

## Rerun one batch

A plan divides the work into batches, each with an ID. To repeat exactly the
tests one job ran, copy the ID:

```sh
struo query test-plan --target tests --format json
struo test tests --test-batch '<batch-id>'
```

The ID stays the same until the target's tests change.

## Replay saved plans on CI workers

To split tests across jobs, make one plan and give each job a part of it.

1. Run the target once, so Struo knows its tests. Then save the plan:

   ```sh
   struo test tests
   struo query test-plan --target tests --format json > plan.json
   ```

2. Pass `plan.json` to each job unchanged. Give every job different batch IDs
   from the plan's `batches` list:

   ```sh
   struo test --plan plan.json \
     --batch '<first-batch-id>' --batch '<second-batch-id>' \
     --format json
   ```

3. Accept a job only if it exited successfully and its output has both
   `"complete": true` and `"success": true`. `complete` means that every batch
   ran. An interrupted job may print nothing, which counts as a failure.

Every job must use the same commit, tools, and settings as the job that made the
plan. Struo refuses a plan that no longer matches, so make a new one after any
change. Plans say which tests to run, so accept them only from your own CI.

Write `plan.json` to a directory Git ignores, or the file itself will count as a
change.

An [infrastructure provider](/guide/infrastructure/#available-providers) can keep
the plan and hand out the parts for you, if it supports sharding.

## Coverage-assisted selection

Following the build graph can select more tests than needed, because one changed
file selects every test in the targets that use it. Some infrastructure providers
record which tests ran which code, and use that to leave more of them out. The
result is an estimate, so it needs regular full runs. See
[Test Selection with Tuist](/guide/infrastructure/tuist-tests).

## Next steps

- [Run Tests](/guide/graph/testing): results, single tests, and batching.
- [Use Struo in CI](/guide/ci): the workflow these commands go in.
- [`struo test`](/reference/cli/test): every selection option.
