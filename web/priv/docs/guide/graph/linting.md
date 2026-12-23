# Linting and Static Analysis

Run linters such as Ruff, ESLint, and SwiftLint through Struo. Unchanged code
isn't checked twice, every linter reports problems in the same format, and one
option decides which problems fail the build.

You keep configuring each linter in its own file, as you do today.

## Run a complete example

Start in a repository where Struo is installed. Pin Ruff so the analyzer
version is part of the repository toolchain:

```sh
mise use ruff@latest
```

Copy a small Python example into `quality/python`:

```sh
struo edit materialize-example ruff_lint ruff-lint-minimal \
  --destination quality/python
```

It adds a target named `lint` to your `struo.star`, whose full name is
`quality/python/lint`. Run it:

```sh
struo lint quality/python/lint
```

A clean starter prints:

```text
struo: lint quality/python/lint complete, 0 errors, 0 warnings, 0 notes
```

Run the same command again. Struo gives you the saved report without starting
Ruff.

## Add linting to existing sources

Declare a lint target for the directory that holds the sources it analyzes. For
example, for sources in `python/`, add this to `struo.star`:

```starlark
def python():
    ruff_lint(
        name = "lint",
        srcs = ["src/**/*.py", "tests/**/*.py"],
        config = ["pyproject.toml"],
        args = ["--select", "E,F,I"],
    )

directory("python", python)
```

Its full name is the directory followed by its `name`:

```sh
struo lint python/lint
```

List the linter's configuration files in `config`. Struo checks the code again
when a source file, one of these files, or the linter's version changes.

## Choose a built-in analyzer

| Ecosystem | Target kind | Analyzer |
| --- | --- | --- |
| Python | [`ruff_lint`](/reference/prelude/ruff_lint) | [Ruff](https://docs.astral.sh/ruff/linter/) |
| JavaScript and TypeScript | [`eslint_lint`](/reference/prelude/eslint_lint) | [ESLint](https://eslint.org/docs/latest/use/command-line-interface) |
| Go | [`golangci_lint`](/reference/prelude/golangci_lint) | [golangci-lint](https://golangci-lint.run/docs/) |
| Swift | [`swiftlint_lint`](/reference/prelude/swiftlint_lint) | [SwiftLint](https://github.com/realm/SwiftLint) |
| Kotlin | [`detekt_lint`](/reference/prelude/detekt_lint) | [detekt](https://detekt.dev/) |
| Elixir | [`credo_lint`](/reference/prelude/credo_lint) | [Credo](https://hexdocs.pm/credo/) |
| Ruby | [`rubocop_lint`](/reference/prelude/rubocop_lint) | [RuboCop](https://docs.rubocop.org/rubocop/) |

Each target-kind reference lists its attributes, default configuration inputs,
tool resolution behavior, and starter slug. Use the native analyzer
configuration rather than reproducing analyzer settings in Struo.

## Control the failure policy

The default policy fails when warnings or errors exist:

```sh
struo lint quality/python/lint
```

Change the threshold without changing the analyzer configuration:

```sh
struo lint quality/python/lint --fail-on error
struo lint quality/python/lint --fail-on note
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
struo --format json lint quality/python/lint
```

The result also names a report file in
[SARIF](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html), a
format that code review tools read. Agents get the same data from the
`struo_lint_target` [tool](/guide/harness).

## Lint the whole workspace

Without a target, `struo lint` runs every lint target of your project, and
continues after one reports problems. Add `--all` to include code from
dependencies:

```sh
struo lint
struo lint --all --fail-on error
```

## Add another analyzer

When no built-in target kind covers a tool, define a project-local Starlark
module. [Custom lint target kinds](/reference/modules/linting) includes a
complete implementation, adapter patterns for portable and native reports, and
a runnable starter returned by `struo query module-contract`.

## Next steps

- [`struo lint` reference](/reference/cli/lint): see every command option.
- [Custom lint target kinds](/reference/modules/linting): wrap an analyzer
  Struo does not ship.
- [Run Tests](/guide/graph/testing): run tests beside your
  analyzers.
- [Target kind index](/reference/prelude/): look up each analyzer kind's
  attributes and starter.
