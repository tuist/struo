# Test Sharding

If one long test job holds up your CI, split the suite across jobs that run at the same time. This is **test sharding**. One job makes a plan that divides the tests into groups, called batches, and the other jobs each run some of them. You can hand out the batches yourself or let an infrastructure provider do it.

## Replay saved plans on CI workers

This works without a provider. Your CI workflow passes the plan between jobs and
decides which batches each one runs.

1. Run the target once, so Struo knows its tests. Then save the plan:

   ```sh
   struo test tests
   struo query test-plan --target tests --format json > plan.json
   ```

2. List the batch IDs, here with [`jq`](https://jqlang.org/), and divide them between
   the jobs so that each ID goes to one job:

   ```sh
   jq -r '.plan.batches[].id' plan.json
   ```

   Pass `plan.json` to each job unchanged, and name its batches there:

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

## Let a provider hand out the parts

A provider can keep the plan and give each job its part, called a shard. You don't
pass a file between jobs or choose batches. This needs an
[infrastructure provider](/guide/infrastructure/#available-providers) that supports it.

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

If your CI supplies the shard plan and index through the environment, you can omit `--shard-plan` and `--shard-index`. See the [test reference](/reference/cli/test) for shard options and defaults.

### Rerun a shard

Raise `--shard-attempt` each time you repeat a shard. On GitHub Actions, Struo
reads the attempt number for you. To replace the report of the same attempt,
raise `--shard-report-revision`.

## Rerun one batch

To repeat on your computer exactly the tests one batch ran, copy the batch ID from the
plan or the job:

```sh
struo test tests --test-batch '<batch-id>'
```

The ID stays the same until the target's tests change.

## Read next

- [Run Affected Tests](/guide/graph/test-selection): leave out tests before you
  split them.
- [CI](/guide/ci#share-a-cache): share a cache between the jobs.
- [`struo test`](/reference/cli/test): look up every plan and shard option.
