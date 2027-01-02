# Lint kinds

Struo comes with no linters. A lint kind that you keep in your repository runs one. Your kind
knows the linter's command and where its report goes. Struo caches the result, prints the findings
in one format and decides whether they fail the run.

Most linters need only the short kind on the [Linting page](/guide/graph/linting). Read on when
your linter writes its own report format, or when you need a field that page doesn't show.

## What a lint kind returns

The kind declares the provider and the verb, and returns a `lint_info` record:

```starlark
providers = ["struo_lint_info"]
verbs = [verb("lint", ["default", "lint_results"])]
```

| Field of `lint_info` | Value |
| --- | --- |
| `outputs.sarif` | Required. The report your actions write, in [SARIF](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html), a common format for the findings of code checkers |
| `outputs.results` | Required. Where Struo writes the findings in its own format |
| `outputs.native_results` | Reports in the linter's own format |
| `scope["requested"]` | The checked files, relative to the workspace. Struo uses this list to name your files when a cached report holds absolute paths from another computer |
| `schema`, `target`, `analyzer`, `command`, `execution`, `metadata` | Optional details that `struo lint` records with the result |

Both required paths are relative to the workspace. Struo checks them before it runs anything. When
the file at `outputs.sarif` isn't a valid report, `struo lint` fails with what the program printed
and caches nothing.

## Run a linter that writes SARIF

One action is enough when the linter can write the report itself:

```starlark
argv = [
    analyzer,
    "--format", "sarif",
    "--output", execution_path(report),
] + sources

run_action(
    argv = argv,
    inputs = sources + config,
    outputs = [report],
    clean_paths = [report],
    create_dirs = [lint_dir],
    success_exit_codes = [0, findings_exit_code],
    toolchain_identity = analyzer_identity,
    identifier = "lint:" + ctx["label"]["id"],
)
```

List in `success_exit_codes` only the codes that the linter documents for "ran fine" and "found
something". A crash or a bad configuration then stays a failure.

## Convert another format

When the linter has only its own format, run it in one action and convert its report in a second:

```starlark
native = lint_dir + "/native-results.json"
adapter = lint_dir + "/native-to-sarif.py"

write_path(adapter, adapter_source)

run_action(
    argv = analyzer_argv,
    inputs = sources + config,
    outputs = [native],
    clean_paths = [native],
    create_dirs = [lint_dir],
    success_exit_codes = [0, findings_exit_code],
    toolchain_identity = analyzer_identity,
    identifier = "lint-native:" + ctx["label"]["id"],
)

run_action(
    argv = [python, adapter, native, report],
    inputs = [adapter, native],
    outputs = [report],
    clean_paths = [report],
    toolchain_identity = adapter_identity,
    identifier = "lint-convert:" + ctx["label"]["id"],
)
```

Return the first report in `outputs.native_results`, so that people can still read it. A change to
the converter repeats only the conversion.

## A complete example

This kind runs a Python program from the repository. The program gets the path of the report and the
files to check, writes the report, and exits with `1` when it found something. Save the kind as
`modules/scripted_lint.star`:

```starlark
def _package_path(ctx, path):
    package = ctx["label"]["package"]
    if package:
        return package + "/" + path
    return path

def _scripted_lint_impl(ctx):
    lint_dir = ctx["build_dir"] + "/lint"
    report = lint_dir + "/report.sarif"
    results = lint_dir + "/lint_results.json"
    sources = glob(ctx["srcs"])
    config = glob(ctx["attr"].get("config") or [])
    data = glob(ctx["attr"].get("data") or [])
    program = _package_path(ctx, ctx["attr"]["program"])
    python = ctx["deps_by_role"]["python"][0]["executable"]
    argv = [
        execution_path(python["path"]),
        program,
        "--report", execution_path(report),
        "--analyzer", ctx["attr"]["analyzer"],
    ] + (ctx["attr"].get("args") or []) + sources
    findings_exit_code = ctx["attr"].get("findings_exit_code")
    if findings_exit_code == None:
        findings_exit_code = 1
    success_codes = [0]
    if findings_exit_code != 0:
        success_codes.append(findings_exit_code)
    inputs = sources + config + data + [program]
    env = {"PYTHONDONTWRITEBYTECODE": "1"}

    if ctx["verb"] == "lint":
        run_action(
            argv = argv,
            inputs = inputs + [python["path"]] + python["runtime_files"],
            outputs = [report],
            clean_paths = [report],
            create_dirs = [lint_dir],
            env = env,
            success_exit_codes = success_codes,
            toolchain_identity = "scripted_lint.v2",
            identifier = "scripted_lint:" + ctx["label"]["id"],
        )

    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "scripted_lint",
        "affected_inputs": inputs,
        "lint_info": {
            "schema": "struo.lint_info.v1",
            "target": ctx["label"]["id"],
            "analyzer": {
                "type": ctx["attr"]["analyzer"],
                "display_name": ctx["attr"]["analyzer"],
                "metadata": {},
            },
            "command": {"argv": argv, "env": env, "cwd": "."},
            "outputs": {
                "sarif": report,
                "results": results,
                "native_results": [],
                "logs": [],
            },
            "scope": {"requested": sources},
            "execution": {
                "cacheable": True,
                "run_from_workspace_root": True,
            },
            "metadata": {},
        },
    }

scripted_lint = target_kind(
    docs = "Runs a project-owned lint adapter and exposes normalized findings.",
    attrs = [
        attr("analyzer", "string", required = True, configurable = False),
        attr("program", "string", required = True, configurable = False),
        attr("config", "list<string>", default = "[]", configurable = False),
        attr("data", "list<string>", default = "[]", configurable = False),
        attr("args", "list<string>", default = "[]", configurable = False),
        attr("findings_exit_code", "int", default = "1", configurable = False),
    ],
    deps = [dep("python", ["struo_executable"], "Python that runs the adapter.", host = True)],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    impl = _scripted_lint_impl,
)
```

Two details keep the cached result right. `inputs` holds everything that can change it: the checked
files, the configuration, the program, and Python with its files. And `PYTHONDONTWRITEBYTECODE` stops
Python from writing files that the action doesn't declare. If you use a program that is installed on
the computer instead, put its path and version in `toolchain_identity`.

Then declare Python and the target in `struo.star`:

```starlark
load("modules/scripted_lint.star", "scripted_lint")

github_release(
    name = "python",
    repository = "astral-sh/python-build-standalone",
    assets = {"*": "cpython-3.14.*-install_only_stripped.tar.gz"},
)

scripted_lint(
    name = "lint",
    srcs = ["src/**/*.txt"],
    dependencies = {"python": ["python"]},
    analyzer = "TODO checker",
    program = "tools/lint_adapter.py",
    findings_exit_code = 1,
)
```

[`github_release`](/reference/prelude/github_release) downloads Python, so nobody has to install it.
Struo can print the program too. It reports lines that contain `TODO`:

```sh
struo query module-contract --format json | jq -r .lint_adapter_starter > tools/lint_adapter.py
struo lock
struo lint lint
```

`struo lint` exits with `1` when it reports a warning or an error. Commit the `struo.lock` directory.
`struo query module-contract` also returns a shorter kind in `lint_starter`, its
target in `lint_target_starter`, and a sample of the results in `normalized_lint_result_example`.

## Check your kind

```sh
struo query validate-module modules/scripted_lint.star
struo query validate-actions lint --verb lint
```

The first command checks the file. The second runs the actions in a sandbox and reports every file they
read or write without declaring it. Then run `struo lint lint` twice. `struo query evidence lint` should
show `cache=hit` for the second run. Look at the findings as well: each one needs a path inside the workspace, a rule name that stays
the same between runs, a severity and a message that says what to fix.
