# Test Sharding

If one long test job holds up your build, split the suite across jobs that run at the same time. This is **test sharding**. Save a plan that groups tests into batches, then give each job a different set of batches from that plan.

::: cards
- checkup_list [Rehearse a split test plan](/reference/cli/test): Check on your machine that each batch runs once before changing CI.

  Help me rehearse splitting one test target using a saved plan. Read https://struo.run/docs-markdown/guide/graph/test-sharding for the exact steps. Use the provider-free saved-plan workflow and keep the plan in a Git-ignored local directory.

  Review the target's tests for side effects, run discovery, and save a plan. Assign each batch ID to exactly one local replay group and run the groups without changing the commit, tools, or settings. Check exit statuses and require complete: true and success: true. Report batch coverage, test totals, and any missing or repeated batches.

  Keep changes local; propose CI edits instead of applying them. Do not upload plans, configure providers, push, publish, deploy, or change shared infrastructure. Report checks you couldn't complete.
:::

<!-- reference -->

One job creates a plan of test groups, called batches. Other jobs run their assigned parts. You can distribute those parts yourself or use an infrastructure provider.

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
