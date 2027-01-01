# What Agents Can Do

To verify an agent's fix, ask for the results of the same test before and after the change. Have the agent reproduce the failure through Struo, make the fix, and rerun that test.

First, [connect the agent to Struo](/guide/harness). Look for `success: true` from the requested build or test. A successful lookup or an old run doesn't prove the fix worked.

::: cards
- checkup_list [Fix one failing test](/reference/mcp/tools): Ask for a reproduced failure and a verified fix, not just an edit.

  Read https://struo.run/docs-markdown/guide/agent-playbook for the exact steps and linked references. Ask me which failing test to fix. Find its target through Struo, reproduce the failure, make the smallest local fix, and rerun the same test. Keep the project's existing test runner.

  Inspect commands for side effects before executing them. Use only safe local tests; stop before deployments, external writes, or shared infrastructure changes. Validate any graph edits, require `success: true` from the final test call, and report the target, before-and-after failures, changed files, and output evidence. Do not weaken tests, invent review findings, commit, or push. If MCP lacks execution tools, ask for permission rather than changing access settings yourself.
:::

<!-- reference -->

The steps name [MCP tools](/reference/mcp/tools). The ones that build, test, run,
or edit exist only when the server was started with `--allow-run`, as the setup
page shows. Each tool has a matching command, so you can repeat what an agent did.

## Build or test part of a project

> Fix the failing test in the parser, and check it with Struo.

1. `struo_query_targets` lists the names to use.
2. `struo_run_tests` with a target runs its tests. The result names each failed
   test and its message.
3. To verify the fix, repeat the call with the same target. Struo can reuse
   cacheable results when the inputs match. To select tests affected by a
   change instead, pass `changed_paths` without a target.

An agent should trust a result only when `success` is `true`. If a query says a
target's details aren't known until it is built, build it once and ask again.

## Create and run a typed graph

> Add a Rust command-line tool to this repository with Struo.

1. `struo_query_workspace` returns the project's root. Write files only below it.
2. `struo_list_target_kinds` with a short `query`, such as `rust`, finds the right
   kind. Always pass a query: the full list is long.
3. `struo_query_schema` describes the kind's settings and examples.
4. `struo_query_example` shows a working declaration. The agent writes the program,
   then adds the target to `struo.star` with the project's own paths and names.
5. `struo_validate_workspace` checks the whole project. Each problem comes with a
   way to fix it. Repeat until `valid` is `true`.
6. `struo_build_target` and `struo_run_target` try the result. A run returns what
   the program printed.

To change targets later, use `struo_apply_edit` and then validate again. It
refuses to edit targets that a function called with arguments or a `for` creates, so
edit that file directly.

## Adopt existing test runners

> Run this repository's pytest and Vitest suites through Struo.

1. Read the project's own test configuration first. Keep the runners it uses.
2. `struo_list_target_kinds` with `query: "pytest vitest"` finds both kinds in one
   call.
3. Declare one target for each test suite. Check each with
   `struo_validate_target`, then create them all with one `struo_apply_edit`.
4. `struo_run_tests` runs each target once. Struo learns which tests exist and can
   split them on later runs.
5. Run them again without a change. Tests that can be cached should now come from
   the cache.

[Run Tests](/guide/graph/testing) has the details.

## Run an annotated script

> Cache our code generation script.

1. Add [`# struo` lines](/guide/scripted/) for what the script reads and writes.
2. `struo_validate_script` checks them without running the script.
3. `struo_exec_script` runs it. Call it twice: the second result should be a cache
   hit.

## Compare fresh executions

> Check that our release build gives the same result every time.

Pass `verify_reproducible: true` to `struo_build_target` or `struo_exec_script`.
Struo does the work twice from scratch, including everything it depends on, and
compares the outputs. Read `success` for the answer. Report a pass as "no
difference between two runs", since it proves no more than that.

See [Checks](/reference/checks#check-repeated-execution).

## Adopt an unfamiliar external rule

> This plugin has no Struo target kind. Write one for the part we use.

1. Find the plugin's own source or documentation. `struo_fetch_external_source`
   reads a public page and returns a digest, which identifies exactly what was
   read.
2. `struo_query_module_contract` returns the rules for writing a target kind, with
   working examples.
3. Write a kind that covers only what the project needs, and record where it came
   from with `source_reference(...)`.
4. `struo_validate_module` checks it. Then declare a target that uses it, build
   it, and look at the output files.

A kind that passes validation can still do the wrong thing. Compare its output
with the original tool's.

## Follow build and test progress

An agent that runs `struo build` or `struo test` in a shell can watch its
progress. Set `STRUO_PROGRESS` to a file path, and read the last complete line of
that file while the command runs:

```sh
STRUO_PROGRESS=/tmp/progress.jsonl struo test
```

[Progress File](/reference/progress) lists the fields.

## Use project memory safely

To see what ran before, use `struo_query_evidence` to read the records from
this checkout, including work by other agents. Struo can reuse a whole target
without adding a record, so check the run summary for that build.

A record describes the code as it was then. To check the current code, run
the test again and check whether Struo reused a result.

[Review findings](/guide/memory/reviews) are opinions, not test results. An agent
can read them and can't write them through MCP. It must not create any to get
past a check.

## Check before reporting success

- The files are under the root that `struo_query_workspace` returned.
- `struo_validate_workspace` reports `valid: true`.
- The build or test the person asked for returned `success: true`.
- The output files exist and contain what they should.

## Next steps

- [MCP tools](/reference/mcp/tools): inputs and results of every tool.
- [Project memory](/guide/memory/): look up past runs and reviews before repeating work.
- [Loops](/guide/loops): let Struo decide what an agent does next.
- [Starlark](/guide/graph/starlark): the format to use when targets
  repeat.
