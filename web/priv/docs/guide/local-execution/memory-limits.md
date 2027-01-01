# Memory Limits

If builds slow down your computer, leave room for other programs by limiting how much work starts at once. By default, Struo budgets two thirds of the memory visible to your computer or container.

For example, `struo --memory-limit 2GiB build app` gives the build a 2 GiB budget. Struo uses memory estimates to decide which steps can run together. They can use more than the budget, so set a hard limit through your operating system or container if you need one.

::: cards
- checkup_list [Budget a local build](/reference/sdk#memory-for-builds): Try a budget and measure how much memory the build uses when possible.

  Help me fit a local Struo build or test within a memory budget. Read https://struo.run/docs-markdown/guide/local-execution/memory-limits for exact steps and the difference between estimates and hard limits.

  Ask which safe target and budget to use. Inspect its actions, the host or container's visible memory, and any other builds sharing the machine. Run the chosen local command with an explicit --memory-limit and, if needed, --cpu-limit. Report the command, exit status, elapsed time, and observed peak memory when measurement is available. Explain that a cached run does not measure the action's memory needs and estimates do not enforce a hard cap.

  Keep changes local. Do not alter host or container limits, kill unrelated processes, change shared infrastructure, delete caches, or commit.
:::

<!-- reference -->

## Set a memory limit

Add `--memory-limit` to any command:

```sh
struo --memory-limit 2GiB build app
```

Use units such as `MiB` and `GiB`, or `MB` and `GB`. A plain number means bytes. The
option works before or after the command name.

A lower limit means fewer [actions](/guide/concepts#action) at the same time. If a build becomes too slow, raise
the limit in steps.

Struo decides from estimates. Each action has one, 250 MiB unless its target says
otherwise, and Struo starts another only when it fits. An action with an estimate above
the whole limit runs alone. A command can still use more memory than its estimate, so to
stop one at an exact size, use a container or an operating system limit and set
`--memory-limit` below it.

## Set a CPU limit

```sh
struo --cpu-limit 4 test app
```

This limits how many CPUs Struo plans for. A tool that starts its own threads can use
more, so also set the tool's own option when that matters.

## Run several builds on one machine

Each command has its own limits. Two builds started separately can together use twice
the amount, so give each one a smaller limit.

Commands that Struo starts inside a build, such as test workers, share the limit of the
command that started them.

Builds in different copies of a repository do share work. When two of them need the same
action at the same time, one runs it and the other uses the result.

## Next steps

- [Local Cache](/guide/local-execution/local-cache): limit how much disk space Struo uses.
- [Remote Execution](/guide/infrastructure/remote-execution): move heavy work to another
  computer.
- [CLI reference](/reference/cli/): see every global option.
