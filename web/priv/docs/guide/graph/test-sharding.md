# Test Sharding

Run one set of tests in several CI jobs at the same time, so the slowest job
decides how long you wait and not the sum of all tests.

One job makes a plan that lists the tests in groups, called batches. The other
jobs each run a part of it. You can hand out the parts yourself, or let an
infrastructure provider do it.

## Replay saved plans on CI workers

This works without a provider. Your CI workflow passes the plan between jobs and
decides which batches each one runs.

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

## Let a provider hand out the parts

A provider can keep the plan and give each job its part, called a shard. You don't
pass a file between jobs or choose batches.

::: info Needs a provider
[Tuist](/guide/infrastructure/tuist#create-and-connect-a-project) is the only
[infrastructure provider](/guide/infrastructure/#available-providers) that supports
this today.
:::

After a full test run, make the plan in one job:

```sh
struo query test-plan --shards 4 --reference "$CI_EXECUTION_ID" --format json
```

```json
{"shard_plan_id":"<UUID>","shards":[0,1,2,3]}
```

`--reference` identifies this CI run. Struo detects it on supported CI services,
so you can leave it out there. Add `--changed-path` or `--coverage-selection` to
split only the [affected tests](/guide/graph/test-selection).

Start one job for each number in `shards`:

```sh
struo test --shard-plan "$SHARD_PLAN_ID" --shard-index "$SHARD_INDEX" --jobs 4
```

A job with nothing to do succeeds. A job fails when a test fails or a result is
missing.

If the environment sets `TUIST_SHARD_PLAN_ID` and `TUIST_SHARD_INDEX`, you can leave
out `--shard-plan` and `--shard-index`.

### Rerun a shard

Raise `--shard-attempt` each time you repeat a shard. On GitHub Actions, Struo
reads the attempt number for you. To replace the report of the same attempt,
raise `--shard-report-revision`.

## Rerun one batch

A plan divides the work into batches, each with an ID. To repeat exactly the
tests one job ran, copy the ID:

```sh
struo query test-plan --target tests --format json
struo test tests --test-batch '<batch-id>'
```

The ID stays the same until the target's tests change.

## Next steps

- [Test Selection](/guide/graph/test-selection): leave out tests before you
  split them.
- [Use Struo in CI](/guide/ci): share a cache between the jobs.
- [`struo test`](/reference/cli/test): every plan and shard option.
