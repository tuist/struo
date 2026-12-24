# `sarif_lint`

Runs any linter that can write a
[SARIF](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html) report, and
gives its findings to [`struo lint`](/reference/cli/lint).

```starlark
github_release(name = "ruff", repository = "astral-sh/ruff")

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.py"],
    command = ["ruff", "check", "--output-format", "sarif", "$(SRCS)"],
    tools = ["ruff"],
    data = ["ruff.toml"],
)
```

The [Linting guide](/guide/graph/linting) runs this example and lists the command for
other linters.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `command` | list&lt;string&gt; | yes |  | The linter and its arguments. See [write the command](#write-the-command) |
| `tools` | list&lt;string&gt; | no | `[]` | Targets that provide the linter and the programs it runs |
| `data` | list&lt;string&gt; | no | `[]` | Other files the linter reads, such as its configuration |
| `findings_exit_code` | int | no | `1` | Exit code that means the linter ran and found problems |
| `cwd` | string | no | `.` | Directory to run in, from the workspace root |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the command |

`command` and `env` accept `select()`.

## Write the command

Struo starts the program directly, without a shell. Two forms are replaced:

| Form | Becomes |
| --- | --- |
| `$(SRCS)` | Every file in `srcs`, each as its own argument. It must be an argument of its own |
| `$(REPORT)` | The file the linter writes its report to, as in `"--output-file=$(REPORT)"` |

Without `$(REPORT)`, Struo reads the report from what the command prints.

Exit code 0 and `findings_exit_code` mean the report is complete. Any other code fails
the target, so a crash is never mistaken for clean code.

## Where the program comes from

The first entry of `command` is the name of a program that a target in `tools`
provides: one of the `executables` of a [`github_release`](/reference/prelude/github_release),
or the name of a target that builds a program. The command finds the other programs in
`tools` on its `PATH`, next to the system directories. Its `HOME` is a private
directory, so your personal settings don't change the result for everyone else.

A program that no target provides comes from your computer, or from the workspace when
you write a path such as `./scripts/lint`. Struo can't tell when such a program changes,
so it runs every time instead of reusing the last report. It gets your shell's
environment.

## Providers and verbs

Providers: `struo_lint_info`.

- `lint`: `default`, `lint_results`.

For a linter that can't write SARIF, write a
[custom lint target kind](/reference/modules/linting) that converts its report.

```sh
struo query schema sarif_lint
struo query example sarif_lint sarif-lint-minimal
```
