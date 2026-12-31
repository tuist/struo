# Linting and Static Analysis

Skip repeat checks for problems such as unused imports. Tell Struo which files and settings your code checker, or linter, reads. You can reuse results when those inputs match and read findings from different tools in one format.

::: cards
- checkup_list [Add a lint check](/reference/cli/lint): Check that one known problem appears at the right file and line.

  Help me run one existing linter through Struo. Read https://struo.run/docs-markdown/guide/graph/linting for the exact rule and report contract. Keep the linter's configuration and version policy, and declare the files and configuration it reads.

  Use a safe local sample to verify one expected finding and its file location, then a clean sample to verify success. Run the unchanged lint target twice and report cache behavior, saved report paths, and exit statuses. Don't weaken lint rules to get a passing result.

  Keep changes local and do not auto-fix application code without approval. Do not push, publish, deploy, or change shared infrastructure. Show the diff and any unverified behavior.
:::

<!-- reference -->

Keep the rule in your repository. The linter keeps its own configuration file.

## Run a complete example

This example checks a Python file with [Ruff](https://docs.astral.sh/ruff/). You only
need Struo, which downloads Ruff for you. Create a directory with one file that has
an unused import:

```sh
mkdir -p lint-demo/src lint-demo/tools
cd lint-demo
echo 'import os' > src/main.py
```

Save the rule as `tools/lint.star`:

```starlark
def _ruff_lint_impl(ctx):
    ruff = ctx["deps_by_role"]["ruff"][0]
    sources = glob(ctx["srcs"])
    config = glob(["pyproject.toml", "**/ruff.toml", "**/.ruff.toml"])
    report = ctx["build_dir"] + "/report.sarif"
    if ctx["verb"] == "lint":
        run_action(
            identifier = ctx["label"]["id"] + ":lint",
            argv = [
                execution_path(ruff["executable"]["path"]),
                "check",
                "--no-cache",
                "--output-format",
                "sarif",
            ] + sources,
            inputs = sources + config + [ruff["artifact_root"]],
            outputs = [report],
            stdout = report,
            success_exit_codes = [0, 1],
        )
    return {
        "affected_inputs": sources + config,
        "lint_info": {
            "outputs": {"sarif": report, "results": ctx["build_dir"] + "/results.json"},
            "scope": {"requested": sources},
        },
    }

ruff_lint = target_kind(
    docs = "Checks Python files with Ruff.",
    deps = [dep("ruff", ["struo_executable"], "The Ruff program.", host = True)],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _ruff_lint_impl,
)
```

The rule runs Ruff on the target's files and saves what it prints. Ruff writes its report
in [SARIF](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html), a format
most linters can write and Struo reads. Ruff exits with 1 when it finds problems, so
`success_exit_codes` lists 1 too.

Save this as `struo.star`. It loads the rule, declares Ruff, and declares a
[target](/guide/concepts#target) with the files to check:

```starlark
load("tools/lint.star", "ruff_lint")

github_release(name = "ruff-cli", repository = "astral-sh/ruff", executables = ["ruff"])

ruff_lint(
    name = "lint",
    srcs = ["src/**/*.py"],
    dependencies = {"ruff": ["ruff-cli"]},
)
```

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
`struo.lock/tools/ruff-cli.toml`. Commit that file, so everyone runs the same Ruff on
Linux, macOS and Windows. `struo lock --update ruff-cli` moves to a newer one. The target
isn't called `ruff`, because Ruff reads any file named `ruff.toml` as its configuration.

Run `struo lint lint` again. Struo gives you the saved report without starting Ruff.
Remove the import, and the report is clean:

```text
struo: lint lint complete, 0 errors, 0 warnings, 0 notes
```

## List everything the linter reads

Struo checks the code again when something in `inputs` changes: a source file, the
linter, or its configuration. Add every other file your linter reads to `inputs`. If you
leave one out, changing it gives you the old report. `glob` looks only in the target's
directory, so configuration in a parent directory needs its own entry.

## Lint one directory of a repository

Commands run from the root of the repository, and `srcs` starts from the target's
directory. For sources in `python/src`, declare the target like this:

```starlark
load("tools/lint.star", "ruff_lint")

github_release(name = "ruff-cli", repository = "astral-sh/ruff", executables = ["ruff"])

def python():
    ruff_lint(
        name = "lint",
        srcs = ["src/**/*.py"],
        dependencies = {"ruff": ["ruff-cli"]},
    )

directory("python", python)
```

Its full name is the directory followed by its `name`:

```sh
struo lint python/lint
```

## Use another linter

Copy the rule, and change the program, its arguments, and the exit codes. A linter that
prints its report uses `stdout = report`, as Ruff does. One that writes a file gets
`execution_path(report)` in its arguments instead. Give that one
`create_dirs = [ctx["build_dir"]]` and `clean_paths = [report]` too, so a run that stops
early can't leave you with the previous report.

| Linter | Problems exit with | Report | Arguments |
| --- | --- | --- | --- |
| SwiftLint | 2 | Printed | `lint --reporter sarif`, files |
| golangci-lint | 1 | File | `run --output.sarif.path=<report> ./...` |
| detekt | 2 | File | `--input src --report sarif:<report>` |
| ESLint | 1 | Printed | `--format @microsoft/eslint-formatter-sarif`, files |
| RuboCop 1.91+ | 1 | Printed | `--format sarif`, files |
| Credo | 0 | Printed | `credo --mute-exit-status --format sarif` |

Some of them need more:

- SwiftLint names its macOS files differently. Declare it with the `assets` shown in the
  [`github_release` reference](/reference/prelude/github_release).
- detekt runs Java. Declare one, such as `adoptium/temurin21-binaries` with
  `assets = {"*": "OpenJDK21U-jre_*"}`, and put it in `PATH` as the next section does
  for Go.
- ESLint runs with Node.js, which `actions/node-versions` provides. Start the command
  with Node.js and `node_modules/eslint/bin/eslint.js`, and add
  `@microsoft/eslint-formatter-sarif` to your `package.json`.
- Credo runs through `mix`. Install and compile your dependencies first, or Mix prints
  its progress into the report. Credo's exit code changes with the kinds of problems it
  finds, so `--mute-exit-status` leaves them to the report.

### A linter that runs another program

golangci-lint runs Go, so its rule takes both. A command starts with an empty
environment, so `env` says where Go is and gives it a home directory. `cwd` runs it in
the target's directory, where `go.mod` is, and `--path-prefix` puts that directory back in
the reported paths. This rule works on Linux and macOS:

```starlark
def _golangci_lint_impl(ctx):
    linter = ctx["deps_by_role"]["golangci_lint"][0]
    go = ctx["deps_by_role"]["go"][0]
    sources = glob(ctx["srcs"]) + glob(["go.mod", "go.sum", ".golangci.*"])
    report = ctx["build_dir"] + "/report.sarif"
    home = ctx["scratch_dir"] + "/home"
    go_directory = execution_path(go["executable"]["path"]).rsplit("/", 1)[0]
    if ctx["verb"] == "lint":
        run_action(
            identifier = ctx["label"]["id"] + ":lint",
            argv = [
                execution_path(linter["executable"]["path"]),
                "run",
                "--output.sarif.path=" + execution_path(report),
                "--path-prefix=" + ctx["label"]["package"],
                "./...",
            ],
            cwd = ctx["label"]["package"] or ".",
            env = {"HOME": execution_path(home), "PATH": go_directory + ":/usr/bin:/bin"},
            inputs = sources + [linter["artifact_root"], go["artifact_root"]],
            outputs = [report],
            clean_paths = [report],
            create_dirs = [ctx["build_dir"], home],
            success_exit_codes = [0, 1],
        )
    return {
        "affected_inputs": sources,
        "lint_info": {
            "outputs": {"sarif": report, "results": ctx["build_dir"] + "/results.json"},
            "scope": {"requested": sources},
        },
    }

golangci_lint = target_kind(
    docs = "Checks Go code with golangci-lint.",
    deps = [
        dep("golangci_lint", ["struo_executable"], "The golangci-lint program.", host = True),
        dep("go", ["struo_executable"], "Go, which golangci-lint runs.", host = True),
    ],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _golangci_lint_impl,
)
```

Declare both programs and the target in `struo.star`:

```starlark
load("tools/lint.star", "golangci_lint")

github_release(name = "golangci-lint", repository = "golangci/golangci-lint")
github_release(
    name = "go-sdk",
    repository = "actions/go-versions",
    executables = ["go"],
)

golangci_lint(
    name = "lint",
    srcs = ["**/*.go"],
    dependencies = {"golangci_lint": ["golangci-lint"], "go": ["go-sdk"]},
)
```

### A linter installed on your computer

Find the program with `host_which`. Struo can't tell when it changes, so turn off
caching, and let it use your environment:

```starlark
def _rubocop_lint_impl(ctx):
    sources = glob(ctx["srcs"])
    report = ctx["build_dir"] + "/report.sarif"
    if ctx["verb"] == "lint":
        run_action(
            identifier = ctx["label"]["id"] + ":lint",
            argv = [host_which("rubocop"), "--format", "sarif"] + sources,
            inputs = sources + glob([".rubocop.yml"]),
            outputs = [report],
            stdout = report,
            success_exit_codes = [0, 1],
            cacheable = False,
            inherit_parent_env = True,
        )
    return {
        "affected_inputs": sources,
        "lint_info": {
            "outputs": {"sarif": report, "results": ctx["build_dir"] + "/results.json"},
            "scope": {"requested": sources},
        },
    }

rubocop_lint = target_kind(
    docs = "Checks Ruby files with RuboCop.",
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _rubocop_lint_impl,
)
```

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
- [`github_release`](/reference/prelude/github_release): choose a version or a file.
