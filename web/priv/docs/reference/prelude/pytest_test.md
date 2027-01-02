# `pytest_test`

A `pytest_test` runs Python tests with pytest. Struo records each test by its pytest node ID, so
you can run one test, split a suite into batches, or run only the affected tests. Declare one
for each group of tests that share settings.

## Example

When `pyproject.toml` declares pytest, you need no declaration. Run `struo lock` once, and
`struo test tests` runs the suite. See
[`python_dependencies`](/reference/prelude/python_dependencies) for what Struo reads from that
file.

To choose the files yourself, declare the packages and the tests. Struo installs the packages
with [uv](https://docs.astral.sh/uv/), which has to be on `PATH` with Python 3.11 or later:

```starlark
python_dependencies(name = "packages", requirements = ["pytest==8.4.2"])

pytest_test(
    name = "tests",
    srcs = ["money.py", "test_money.py"],
    packages = "packages",
)
```

Run `struo lock` and commit `struo.lock/`. Anyone with the checkout can then run
`struo test tests` without installing pytest. In a project whose packages come from
`pyproject.toml`, write `packages = "python"`. Several suites can share one
`python_dependencies` target.

### Use an installed pytest

Without `packages`, the Python that runs the tests must be able to import pytest. Name it in
`python`, such as `python = ".venv/bin/python"`. Otherwise Struo looks in the workspace's virtual
environment, then for an installed `pytest` command, and uses the Python that command names or
one beside it.

### Import your own code

pytest puts the directory of each test file on the import path. Tests in a directory of their own,
such as `tests/`, therefore can't import a module at the project root. Tell pytest where your code is
in `pyproject.toml`:

```toml
[tool.pytest.ini_options]
pythonpath = ["."]
```

Use `["src"]` for a `src` directory. Without a `pyproject.toml`, set
`args = ["-o", "pythonpath=."]` on the target.

Print the complete starter, with its source files:

```sh
struo query example pytest_test pytest-test-minimal
```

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

List fixtures and other files the tests read in `srcs`, `config`, or `data`. Otherwise a change to them does not rerun the tests.

## Dependency Edges

`deps` names targets whose changes should select this test target.

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

`test-discovery` lists the tests without running them.

## Runs and batches

The first `struo test` runs the whole target and records its tests. Later runs can use that list
to split the work and to run single tests. To see the list and run up to four batches at once:

```sh
struo test tests
struo query test-manifest tests
struo test tests --jobs 4
```

One batch holds one test file by default. Set `batching` to `case` for one batch per test, or to
`target` to keep everything together. When the list is missing or out of date, Struo runs the
whole target once before it splits the work.

Subtests appear under the test they belong to. A failed subtest fails that test, and a skipped one
does not skip it. When pytest stops early, such as with `--maxfail=1`, the tests that never ran
count as skipped and the suite still fails.

[Testing and Scheduling](/guide/graph/testing) explains how to run one test or only the affected
ones.

## Which tests pytest finds

pytest collects from the directories of `srcs` with its own ignore rules, including
`collect_ignore`, and reads the settings closest to those files. Struo then rejects any test
file that `srcs` does not match, also when a project hook allows it. Selecting a single test
happens after collection, so it cannot bring back an ignored file.

`test-discovery` always collects again, without cached results. A collection error gives no
list.

## Coverage

With `coverage_per_test = True`, Struo measures which product files each test reaches, and can
use that to select tests. List the product files in `coverage_sources`. The Python you chose
must import both pytest and coverage.py.

Every test runs in its own process, and nothing comes from the action cache. Coverage is
incomplete when you run only some tests, when a test fails or is skipped, or when it starts a
subprocess, because the measurement does not follow it. Files without measurements always select
tests through the graph. A change to the tests, data, configuration, Python, collector, or
environment starts a new coverage history.
