---
title: Declare the tools your build uses
date: 2026-12-24
---

Declare a program that a project publishes on GitHub in `struo.star`, and Struo
downloads it for the targets that use it. Nobody has to install it first:

```starlark
github_release(name = "jq", repository = "jqlang/jq")

genrule(
    name = "count",
    srcs = ["entries.json"],
    outs = ["count.txt"],
    tools = ["jq"],
    cmd = "$(location jq) length $< > $@",
)
```

`struo lock` picks the version and records the file and checksum for Linux, macOS and
Windows in `struo.lock/tools`. Builds use exactly those files, and
`struo lock --update jq` moves to a newer version. Private repositories and GitHub
Enterprise work too.

For a program with download links on its own site, such as Terraform,
[`http_release`](/reference/prelude/http_release) takes the link for each platform and pins
them the same way. It can compare the files with the checksums that the project publishes.

`genrule`, `oci_pull`, `oci_push`, scripts and your own target kinds can use these tools.
[System Dependencies](/guide/graph/system-dependencies#programs-from-github-releases)
shows how, and the [reference](/reference/prelude/github_release) lists every option.

## Lint rules live in your repository

Struo no longer comes with linters. `ruff_lint`, `eslint_lint`, `golangci_lint`,
`swiftlint_lint`, `detekt_lint`, `credo_lint` and `rubocop_lint` are gone. If your
`struo.star` uses one of them, copy the rule from the
[Linting guide](/guide/graph/linting) into your repository and load it. The guide lists
the arguments for each of these linters. RuboCop now has to be 1.91 or later, and ESLint
needs the `@microsoft/eslint-formatter-sarif` package. `struo lint` works as before.

When a linter stops without a valid report, Struo now shows what it printed and runs it
again next time. Before, it saved the empty report and hid the message.

Lint results from a shared cache now name the files in your checkout. Before, a report
made on another computer could show that computer's paths.
