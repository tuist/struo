# `pytest_test`

Python tests run with pytest.

## Start Here

If you declare pytest in [`pyproject.toml`](/reference/prelude/python_dependencies),
run `struo lock` and then `struo test tests`. Struo discovers the suite without
a `struo.star`. To choose your own files, declare `pytest_test` with `packages = "python"`.

With Python 3.11 or later and [uv](https://docs.astral.sh/uv/) on `PATH`,
you can also declare both packages and tests in `struo.star`:

```starlark
python_dependencies(name = "packages", requirements = ["pytest==8.4.2"])

pytest_test(
    name = "tests",
    srcs = ["money.py", "test_money.py"],
    packages = "packages",
)
```

Run `struo lock` once and commit `struo.lock/`. Anyone with the checkout can
then run `struo test tests` without installing pytest. To rerun just `test_two`,
use `struo test tests --test-unit 'tests::test_money.py::test_two'`.

Struo reports subtests under their parent test. A failed subtest fails the
parent. Skipping an individual subtest doesn't skip the whole test.
If pytest stops early, for example with `--maxfail=1`, Struo reports the
collected cases that never ran as skipped. The suite still fails.

Several suites can share a [`python_dependencies`](/reference/prelude/python_dependencies)
target. Set `python` there if you need a specific interpreter. Both generated
and explicit suites use a temporary virtual environment with locked console
scripts on `PATH`. Explicit targets still restrict collection to `srcs`.
For `coverage_per_test`, use an installed environment instead.

### Use an installed pytest

Without `packages`, the selected interpreter must import pytest. If you omit
`python`, Struo first uses the workspace virtual environment. It
then finds the installed pytest command and uses the interpreter named by that
command or a neighboring Python interpreter. You can also set an absolute or
workspace-relative interpreter path explicitly. A common direct installation
is:

```sh
python3 -m pip install pytest
```

Retrieve the runnable starter when you want a complete declaration and sample
tests:

```sh
struo query example pytest_test pytest-test-minimal --format json
```

Copy the declaration below into `struo.star`, adjust `srcs` for the project,
then establish discovery and run the file batches:

```sh
struo test tests --format json
struo query test-manifest tests --format json
struo test tests --jobs 4 --format json
```

The first command runs the complete target. Later runs can use the resulting
manifest for automatic batching and exact selection. See
[Testing and Scheduling](/guide/graph/testing) for affected plans, case-level
batching, and exact unit commands.

## Description

`pytest_test` invokes pytest through the selected Python interpreter, records
stable node identifiers, and writes normalized Struo results. A complete run
discovers cases for exact interactive execution and automatic scheduling.

Pytest collects from the declared source directories using its native ignore
rules, including `collect_ignore`. Only files matched by `srcs` may be collected;
exact case selection happens after native collection and cannot re-include an
ignored module. Include nested `conftest.py` files and other collection inputs
in `config` or `data` so changes invalidate discovery and cached results.

Configuration discovery uses the declared source paths, so package-local
pytest settings are preserved. Native ignore hooks run before Struo enforces
the source boundary; returning `False` from a project hook cannot admit an
undeclared test file.

Automatic batching uses one batch per test file by default. Set `batching` to
`case` for one batch per discovered case, or `target` to keep one batch for the
target. A missing or stale manifest runs the whole target once before Struo
uses smaller batches.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `python` | string | no | automatic | Python interpreter name, absolute path, or workspace-relative path |
| `packages` | target | no | unset | A `python_dependencies` target that includes pytest. Cannot be combined with `python` or `coverage_per_test` |
| `config` | list&lt;string&gt; | no | `pyproject.toml`, `pytest.ini`, `conftest.py` | Additional configuration inputs. Struo always tracks pytest configuration and `conftest.py` from each source directory up to the workspace root |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data inputs read by tests |
| `args` | list&lt;string&gt; | no | `[]` | Additional pytest arguments |
| `coverage_per_test` | bool | no | `false` | Run each current case in an isolated process using coverage.py |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product Python source globs to instrument; required with `coverage_per_test` |
| `env` | map&lt;string, string&gt; | no | `{}` | Test environment variables. Tests get a private `HOME` unless you set `HOME` here or list it in `env_inherit` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |
| `batching` | string | no | `file` | Automatic granularity: `file`, `case`, or `target` |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no | empty | Optional timeout in milliseconds |

## Dependency Edges

`deps` names targets whose changes should select this test target.

## Providers and Verbs

The target emits `struo_test_info` and exposes `test` with the `default`,
`test_results`, and `logs` output groups.

It also exposes `test-discovery` with the `test_inventory` output group.
This uncached action collects the current native node identifiers without
executing test bodies or using retained test results. Native ignore rules,
configuration and declared source boundaries still apply. A collection error
does not publish an inventory.

Set `coverage_per_test = true` and declare product paths in `coverage_sources`
to collect attributed observations for opt-in approximate selection. The
chosen interpreter must import both pytest and coverage.py. Collection,
measurement and evidence assembly bypass the action cache. Every current
case runs separately; selected runs and skipped or failed cases cannot
establish complete replacement checkpoints. Starting a subprocess makes
coverage incomplete because the parent measurement does not cover its work.
Uninstrumented paths always retain graph-selected work. Test, data,
configuration, interpreter, collector and environment identities bind the
coverage history scope.

## Example

```starlark
pytest_test(
    name = "tests",
    srcs = ["tests/**/*.py"],
    python = ".venv/bin/python",
    labels = ["unit"],
)
```

Declare fixtures, configuration, and runtime files through `srcs`, `config`,
or `data` so they participate in caching and manifest freshness.
