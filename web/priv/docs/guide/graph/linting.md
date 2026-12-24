# Linting and Static Analysis

Run linters such as Ruff, ESLint, and SwiftLint through Struo. Unchanged code
isn't checked twice, every linter reports problems in the same format, and one
option decides which problems fail the build.

You keep configuring each linter in its own file, as you do today.

## Run a complete example

This example checks a Python file with [Ruff](https://docs.astral.sh/ruff/). You only
need Struo, which downloads Ruff for you. Create a directory with one file that has
an unused import:

```sh
mkdir -p lint-demo/src
cd lint-demo
echo 'import os' > src/main.py
```

Save this as `struo.star`. The first line declares Ruff. The lint
[target](/guide/concepts#target) says how to run it, and `tools` gives it the program:

```starlark
github_release(name = "ruff", repository = "astral-sh/ruff")

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.py"],
    command = ["ruff", "check", "--output-format", "sarif", "$(SRCS)"],
    tools = ["ruff"],
)
```

`$(SRCS)` stands for the files in `srcs`. The command asks Ruff for a report in
[SARIF](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html), a format most
linters can write and Struo reads.

Choose the version of Ruff, then run the linter:

```sh
struo lock
struo lint lint
```

```text
struo: lint lint complete, 1 errors, 0 warnings, 0 notes
src/main.py:1:8: error[F401]: `os` imported but unused
```

`struo lock` writes the newest version and its checksums to
`struo.lock/tools/ruff.toml`. Commit that file, so everyone runs the same Ruff on
Linux, macOS and Windows. `struo lock --update ruff` moves to a newer one.

Run `struo lint lint` again. Struo gives you the saved report without starting Ruff.
Remove the import, and the report is clean:

```text
struo: lint lint complete, 0 errors, 0 warnings, 0 notes
```

## Add linting to existing sources

Declare a lint target for the directory that holds the sources it checks. For
example, for sources in `python/`, add this to `struo.star`:

```starlark
github_release(name = "ruff", repository = "astral-sh/ruff")

def python():
    sarif_lint(
        name = "lint",
        srcs = ["src/**/*.py", "tests/**/*.py"],
        command = ["ruff", "check", "--output-format", "sarif", "$(SRCS)"],
        tools = ["ruff"],
        data = ["pyproject.toml"],
    )

directory("python", python)
```

Its full name is the directory followed by its `name`:

```sh
struo lint python/lint
```

List the linter's configuration files in `data`. Struo checks the code again when a
source file, one of these files, the command, or the linter's version changes.

## Use another linter

Any linter that writes SARIF works the same way. Declare the program, and name that
target after it.

SwiftLint exits with 2 when it finds problems, so set `findings_exit_code`. It is 1
unless you change it:

```starlark
github_release(name = "swiftlint", repository = "realm/SwiftLint")

sarif_lint(
    name = "lint",
    srcs = ["Sources/**/*.swift"],
    command = ["swiftlint", "lint", "--reporter", "sarif", "$(SRCS)"],
    tools = ["swiftlint"],
    data = [".swiftlint.yml"],
    findings_exit_code = 2,
)
```

golangci-lint writes its report to a file, which `$(REPORT)` names. It also runs Go, so
Go is in `tools` too:

```starlark
github_release(name = "golangci-lint", repository = "golangci/golangci-lint")
github_release(
    name = "go-sdk",
    repository = "actions/go-versions",
    executables = ["go"],
)

sarif_lint(
    name = "lint",
    srcs = ["**/*.go"],
    command = [
        "golangci-lint",
        "run",
        "--output.sarif.path=$(REPORT)",
        "./...",
    ],
    tools = ["golangci-lint", "go-sdk"],
    data = ["go.mod", "go.sum"],
)
```

detekt checks the directory you give it, and runs Java:

```starlark
github_release(name = "detekt-cli", repository = "detekt/detekt")
github_release(
    name = "java",
    repository = "adoptium/temurin21-binaries",
    assets = {"*": "OpenJDK21U-jre_*"},
)

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.kt"],
    command = ["detekt-cli", "--input", "src", "--report", "sarif:$(REPORT)"],
    tools = ["detekt-cli", "java"],
    findings_exit_code = 2,
)
```

ESLint comes from your `package.json`. Add its SARIF formatter,
`@microsoft/eslint-formatter-sarif`, install your packages, and run it with Node.js:

```starlark
github_release(name = "node", repository = "actions/node-versions")

sarif_lint(
    name = "lint",
    srcs = ["src/**/*.js"],
    command = [
        "node",
        "node_modules/eslint/bin/eslint.js",
        "--format",
        "@microsoft/eslint-formatter-sarif",
        "$(SRCS)",
    ],
    tools = ["node"],
    data = ["eslint.config.mjs", "package.json", "package-lock.json"],
)
```

You can also run a linter that is installed on your computer, by leaving out `tools`.
Struo can't tell when that program changes, so it runs every time. For example, RuboCop
1.91 or later:

```starlark
sarif_lint(
    name = "lint",
    srcs = ["**/*.rb"],
    command = ["rubocop", "--format", "sarif", "$(SRCS)"],
    data = [".rubocop.yml"],
)
```

Credo's exit code changes with the kinds of problems it finds. Pass
`--mute-exit-status`, so that Struo reads them from the report instead:

```starlark
sarif_lint(
    name = "lint",
    srcs = ["lib/**/*.ex"],
    command = ["mix", "credo", "--mute-exit-status", "--format", "sarif"],
    data = [".credo.exs", "mix.exs", "mix.lock"],
)
```

Install and compile your Mix dependencies first. Otherwise Mix prints its progress into
the report.

[`sarif_lint`](/reference/prelude/sarif_lint) describes every option, and
[`github_release`](/reference/prelude/github_release) how to choose a version or a file.

## Control the failure policy

The default policy fails when warnings or errors exist:

```sh
struo lint lint
```

Change the threshold without changing the analyzer configuration:

```sh
struo lint lint --fail-on error
struo lint lint --fail-on note
```

`--fail-on error` reports warnings without failing. `--fail-on note` also
gates informational findings.

Many analyzers exit with a nonzero code when findings exist. Struo treats that
as a valid report. Unexpected codes, such as configuration errors or crashes,
fail the command instead of producing a lint result, so a broken analysis is
never mistaken for a clean one.

## Read findings from a tool

Every linter's findings have the same fields: the rule, the severity, the file,
and the line. Ask for them as JSON:

```sh
struo --format json lint lint
```

The result also names the SARIF report file, which code review tools read. Agents get
the same data from the `struo_lint_target` [tool](/guide/harness).

## Lint the whole workspace

Pass `--all` to run every lint target, including those of your dependencies.
Struo continues after one reports problems:

```sh
struo lint --all
struo lint --all --fail-on error
```

Without a name or `--all`, `struo lint` checks what Struo finds in your own projects.
It can leave out targets that only your `struo.star` declares, such as the ones on this
page.

## Convert another report format

For a linter that can't write SARIF, define a target kind that converts its report.
[Custom lint target kinds](/reference/modules/linting) has a complete one to start from.

## Next steps

- [System Dependencies](/guide/graph/system-dependencies): give other targets and
  scripts a pinned tool.
- [`struo lint` reference](/reference/cli/lint): see every command option.
- [Custom lint target kinds](/reference/modules/linting): convert the report of a
  linter that can't write SARIF.
- [Run Tests](/guide/graph/testing): run tests beside your
  analyzers.
- [`sarif_lint`](/reference/prelude/sarif_lint): look up every attribute.
