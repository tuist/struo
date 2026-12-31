# Terminal Integration

You can see whether a build passed without scrolling through its output. In terminals that support status updates, look for progress or a result in the tab or a notification.

If you see stray characters instead, try `struo --terminal-controls=never build app`.

::: cards
- checkup_list [Check terminal output](/reference/progress): Compare interactive status with plain output.

  Check Struo's terminal integration for one safe local build in this project. Read https://struo.run/docs-markdown/guide/local-execution/terminal-controls for exact steps and suppression rules.

  Inspect the target's actions before running. In an interactive terminal, compare a normal run with --terminal-controls=never and record the commands and exit statuses. Check that piped or JSON output contains no terminal status controls. Explain the difference between --quiet and --color=never. If no compatible interactive terminal is available, report that limit instead of claiming tab status or notifications worked.

  Keep the check local. Do not change terminal preferences, configure live reporting, start remote work, run deployment actions, or commit.
:::

<!-- reference -->

## Status in your terminal

While Struo builds, tests, lints, or runs a target, it tells the terminal whether the work is in
progress, done, or failed. Your terminal decides how to show that, such as an icon on the tab or a
notification. It must support the
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status).

`struo exec` sends no status, so a command you run through it can send its own.

## Open a live run

If your [infrastructure provider](/guide/infrastructure/#available-providers) receives live run
reports, Struo prints a link when the run starts:

```text
  ↗ Struo live: https://dashboard.example/runs/123
```

In a terminal that supports links, you can click it. In a log file it is plain text. A fast cached
run can finish before the link appears, and the link then comes after the summary.

## Turn off terminal controls

Struo sends status, clickable links, and flicker-free progress updates only to an interactive
terminal. It sends none of them in CI, to a file or pipe, with `--format json`, or with `TERM=dumb`.

If your terminal shows stray characters, turn them off:

```sh
struo --terminal-controls=never build app
```

Two other options change what you see:

- `--color=never`, or the `NO_COLOR` variable, turns off colors only.
- `--quiet` hides the progress panel and the live link. The tab status keeps working.

Struo also removes color and cursor codes from command output that it shows in the progress panel.
`struo run` and `struo exec` pass your program's output through unchanged.

## Next steps

- [The Sound of Your Build](/guide/local-execution/sound): hear the status of a run.
- [Memory Limits](/guide/local-execution/memory-limits): control how much work runs at once.
- [Progress File](/reference/progress): follow a build or test from a script or an agent.
