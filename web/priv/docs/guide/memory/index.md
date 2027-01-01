# Project Memory and Action Evidence

If you've closed the terminal, you can still check which steps passed or failed and which reused saved results. Run `struo query evidence` to see those records without repeating the work.

You can also check whether a recorded review still applies to your latest commit.

::: cards
- checkup_list [Inspect this project's memory](/reference/memory/): Summarize saved runs without rerunning their commands.

  Show me what Struo remembers about this project. Read https://struo.run/docs-markdown/guide/memory for exact steps and record limits.

  Query existing action evidence and review freshness without running builds or scripts. Report concrete subjects, pass or fail status, cache status, and whether any reviews are stale or unknown. Distinguish historical results from checks of current files. If no records exist, say so rather than treating that as success.

  Keep the inspection local. Do not import records, delete .struo, change project files, start remote work, or commit.
:::

<!-- reference -->

## See what ran

To inspect the results Struo saved from `struo exec`, `struo run`, `struo build`, `struo test` or `struo lint`, run:

```sh
struo query evidence
```

```text
evidence:
  site:build action_result passed cache=miss exit=0 action=84e28a9c…
```

Each line is one evidence record: what ran, whether it passed, and whether the result
came from the [cache](/guide/concepts#cache). An unchanged build can reuse the
whole target without adding another record. Check the build summary for that
run. A saved record describes the files as they were at the time of the action.

Records stay in the project's `.struo/` directory, on your computer. Deleting that
directory deletes them.

## Next steps

- [Explain a Build Cache Miss](/guide/memory/evidence): compare two runs and find out what
  changed between them.
- [Know Whether a Review Still Applies](/guide/memory/reviews): record a review and
  see when a later change makes it out of date.
- [Connect a Coding Agent](/guide/harness): let a coding agent ask the same questions.
