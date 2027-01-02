# Lint kinds

Struo comes with no linters. A lint kind that you keep in your repository runs one. Your kind
knows the linter's command and where its report goes. Struo caches the result, prints the findings
in one format and decides whether they fail the run.

Most linters need only the short kind on the [Linting page](/guide/graph/linting). Read on when
your linter writes its own report format, or when you need a field that page doesn't show.

## Choose an integration shape

Every lint target must finish with a valid
[Static Analysis Results Interchange Format report](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html).
There are two useful shapes:

1. Invoke the analyzer directly when it can write that report.
2. Capture a native machine-readable report, then run a second declared action
   that converts it.

Keep the conversion in the target kind, because Struo reads only the portable format.

The kind declares the provider and the verb, and returns a `lint_info` record:

```starlark
providers = ["struo_lint_info"]
verbs = [verb("lint", ["default", "lint_results"])]
```

Struo requires two fields of the record. `outputs.sarif` names the report your actions write, and
`outputs.results` the file where Struo writes its own results. You can also set `schema`,
`target`, `analyzer`, `command`, `scope`, `execution`, `metadata`, and `outputs.native_results`
for reports in the linter's own format.

List the checked files, relative to the workspace, in `scope["requested"]`. When a cached report
holds absolute paths from another computer, Struo uses this list to name your files.

## Get the current authoring contract

Ask the installed Struo version for its exact Starlark contract:

```sh
struo query module-contract --format json
```

The result contains `lint_starter`, `lint_target_starter`,
`lint_adapter_starter`, and `normalized_lint_result_example`. A coding agent
can use these fields without relying on remembered function signatures.

## Define a complete lint target kind

The following module runs a project-owned Python adapter. The adapter receives
the report destination and declared sources, writes the portable report, and
uses process code `1` when it found issues.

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

Important parts of this contract:

- `inputs` includes sources, native configuration, additional data, and the
  adapter itself.
- `inputs` also includes the declared Python and its files, so a new version
  cannot reuse an older report. A program that is installed on the computer
  instead needs its path and version in `toolchain_identity`.
- `env` stops Python from writing compiled files beside its own, which
  `struo query validate-actions` would report as undeclared writes.
- `execution_path(report)` gives the process an absolute path for local,
  sandboxed, or remote execution without embedding a host path in the action
  identity.
- `success_exit_codes` separates valid findings from tool crashes.
- `lint_info.outputs.sarif` names the portable report produced by the action. If
  the action leaves anything else there, `struo lint` fails with what the program
  printed and doesn't cache the result.
- `lint_info.outputs.results` reserves the normalized result written by
  `struo lint` after it reads the portable report.
- Both output fields must contain non-empty workspace-relative paths. Struo
  validates them before running the target actions and returns a structured
  repair diagnostic when the provider contract is incomplete.

## Declare the target

Load the kind in `struo.star` and declare the target:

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

[`github_release`](/reference/prelude/github_release) downloads Python, so nobody has
to install it. Pin its version, and commit the `struo.lock` directory:

```sh
struo lock
```

The `lint_adapter_starter` returned by `struo query module-contract` is a
complete adapter that reports lines containing `TODO`. Save it as
`tools/lint_adapter.py`, or replace it with an adapter for the analyzer being
integrated.

## Invoke a native portable reporter directly

When the analyzer already produces the portable report, the implementation can
invoke it directly:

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

Use only process codes documented by the analyzer. A configuration error,
missing plugin, crash, or incomplete report must remain an action failure.

## Convert a native report

When the analyzer only emits its own machine-readable format, declare two
actions:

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

The native report remains inspectable through
`lint_info.outputs.native_results`. The converter is an action input, so a
converter change invalidates only the conversion and its downstream result.

## Validate the integration

Validate the module before registering or executing it:

```sh
struo query validate-module modules/scripted_lint.star --format json
struo query validate-workspace
struo query schema scripted_lint
```

Probe its filesystem contract in a private validation sandbox:

```sh
struo query validate-actions lint --verb lint
```

Run it twice and inspect the current normalized result and durable evidence:

```sh
struo lint lint
struo --format json lint lint
struo query evidence lint --limit 2
```

The second unchanged run should reuse the report. Verify that findings contain
workspace-relative paths, stable rule identifiers, appropriate severities,
and enough message detail for a human or coding agent to repair them.

## Checklist

Before publishing or sharing a lint target kind, confirm that:

- the analyzer and adapter are invoked directly without a shell wrapper;
- every source, configuration file, adapter, plugin, and data file is an
  action input;
- the portable and native reports are declared outputs;
- cleanup and output directories are explicit action setup;
- the analyzer version and adapter behavior participate in action identity;
- only documented finding codes appear in `success_exit_codes`;
- invalid or missing reports fail instead of becoming empty successful runs;
- the target emits `struo_lint_info` and the `lint` verb;
- a real example validates and runs;
- repeated unchanged execution demonstrates cache reuse.
