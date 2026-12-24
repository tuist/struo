---
title: Declare the tools your build uses
date: 2026-12-24
---

Declare a program that a project publishes on GitHub in `struo.star`, and Struo
downloads it for the targets that use it. Nobody has to install it first:

```starlark
github_release(name = "ruff", repository = "astral-sh/ruff")

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.py"],
    command = ["ruff", "check", "--output-format", "sarif", "$(SRCS)"],
    tools = ["ruff"],
)
```

`struo lock` picks the version and records the file and checksum for Linux, macOS and
Windows in `struo.lock/tools`. Builds use exactly those files, and
`struo lock --update ruff` moves to a newer version. Private repositories and GitHub
Enterprise work too.

`sarif_lint`, `genrule`, `oci_pull`, `oci_push` and scripts can use these tools.
[System Dependencies](/guide/graph/system-dependencies#programs-from-github-releases)
shows how, and the [reference](/reference/prelude/github_release) lists every option.

## One target kind for every linter

[`sarif_lint`](/reference/prelude/sarif_lint) runs any linter that writes a SARIF report.
It replaces `ruff_lint`, `eslint_lint`, `golangci_lint`, `swiftlint_lint`,
`detekt_lint`, `credo_lint` and `rubocop_lint`, which are gone. If your `struo.star` uses
one of them, replace it with the example for that linter in the
[Linting guide](/guide/graph/linting#use-another-linter). For Credo, use the command
`["mix", "credo", "--format", "sarif", "--mute-exit-status"]`. RuboCop's report needs a
[custom lint target kind](/reference/modules/linting) that converts it.

When a linter stops without writing a report, Struo now shows what it printed.

Lint results from a shared cache now name the files in your checkout. Before, a report
made on another computer could show that computer's paths.
