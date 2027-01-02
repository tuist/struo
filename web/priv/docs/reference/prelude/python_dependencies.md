# `python_dependencies`

A `python_dependencies` target pins the PyPI packages your Python tests need and installs them, so
that every computer tests with the same versions. Struo reads `pyproject.toml` directly. To run tests, put Python 3.11 or later and
[uv](https://docs.astral.sh/uv/) on `PATH`. You don't need a virtual
environment or a Python lockfile.

## Start with `pyproject.toml`

If your project doesn't declare pytest yet, add it to a dependency group in `pyproject.toml`:

```toml
[dependency-groups]
test = ["pytest==8.4.2"]
```

Then pin the packages and run the tests:

```sh
struo lock
struo test tests
```

Struo creates a target named `python` for the packages and one named `tests` for the suite. It
adds `tests` when the packages include pytest, or when `tox.ini` runs unittest.

### Where Struo finds your requirements

| File | What Struo reads |
| --- | --- |
| `pyproject.toml` | `[project].dependencies` and `requires-python` |
| | The `test`, `tests` and `testing` extras in `[project.optional-dependencies]` |
| | The `dev`, `test` and `tests` groups in `[dependency-groups]`, including their `include-group` entries |
| | `[tool.hatch.envs.test].dependencies` |
| `tox.ini` | Plain PyPI entries in `[testenv] deps` |
| Requirements files | The first one that exists of `requirements/tests.in`, `requirements/tests.txt`, `tests/requirements.txt`, `test-requirements.in`, `test-requirements.txt` and `dev-requirements.txt` |

A requirements file needs one PyPI requirement per line. Struo recognizes the project itself as `.`,
`-e .` or `file:.`. It doesn't run tox, expand tox factors or substitutions, follow pip includes, or
work out dependencies that the project computes when it is built.

A project can list its own extras. When `money` lists `money[helpers]` in its test dependencies, Struo
uses the project's own `helpers` extra instead of downloading `money`. Conditions on the reference and on
the extra both apply. Leave out a version on such a reference if the project's own version isn't numeric.
`run_it` and `run-it` name the same extra, so declaring both is an error.

### How the tests run

pytest reads its own configuration, such as `testpaths` and `python_files`. Tests inside Git submodules
run only if `testpaths` includes them. If pytest's requirement has a condition that rules out the current
system, Struo doesn't create a pytest suite there.

Struo also runs the `python -m unittest` commands in the `[testenv]` section of `tox.ini`, one after
the other, each in a new Python process. Every command must find tests, and a test ID must not appear in two
commands. When a project uses pytest as well, `tests` runs both, and the IDs of the unittest cases contain
`unittest::`:

```sh
struo test tests --test-unit tests::unittest::checks.Money.test_zero
```

pytest and each unittest command get an empty home directory and their own copy of the project, so one
can't change files that the next one reads, or files in your checkout. Tests start in the directory that
holds `pyproject.toml` and can run the programs that the pinned packages install.

The copy leaves out virtual environments, Git metadata, Python caches, build output and untracked files that
`.gitignore` matches. Keep private files such as `.env` untracked and ignored. A symbolic link to a file is
copied only when the file it points to is copied too.

### How the tests import your code

If `pyproject.toml` has a `[build-system].build-backend`, Struo also pins what the build needs and installs
your project in a temporary environment before the tests. Without one, the `tests` suite imports code
from the project root and from `src/`. A [`pytest_test`](/reference/prelude/pytest_test#import-your-own-code)
that you declare yourself needs a setting for that.

The copy has no Git history. For setuptools-scm, Struo takes the version from a numeric `describe-name` tag
such as `v1.2.3` in `.git_archival.txt`, and uses `0+unknown` when there is none.

## Customize the targets in `struo.star`

Declare your own `pytest_test` with `packages = "python"` to replace the
generated suite while keeping dependencies in `pyproject.toml`. To replace
discovery entirely, or when you have no `pyproject.toml`, declare both targets:

```starlark
python_dependencies(name = "packages", requirements = ["pytest>=8,<9"])
pytest_test(name = "tests", srcs = ["money.py", "test_money.py"], packages = "packages")
```

```sh
struo lock
struo test tests
```

## Commit `struo.lock/` with your manifest

`struo lock` reads PyPI metadata and selects direct and transitive versions
itself. It needs neither Python nor uv. Struo
records versions, SHA-256 hashes and environment markers under `struo.lock/pypi/`,
one file per package. The `_project.toml` member records a checksum so Struo
can reject stale or incomplete pins. Each project directory can declare one
`python_dependencies` target. A project in `tools` keeps its pins under
`struo.lock/pypi/tools/`.

After editing dependencies, run `struo lock` again. It prefers existing pins
that still fit. Use `struo lock --update pytest` to move pytest within its
range, or `struo lock --check` to check for changes without writing files.
If a newer release breaks your suite, `struo lock --update pytest@8.4.2`
selects that version when your requirements allow it. Commit the resulting
Struo pins so other machines use the same release.
Package names in updates follow PyPI spelling rules: `My_Lib`, `my.lib` and
`my-lib` select the same pin.

On a clean checkout, run `struo test tests` directly. Struo caches the package
installation separately from test results. On a cache miss, uv installs only
the pinned wheels that match the interpreter and platform, checking their
hashes. The first install needs access to the packages. If a native project has
`uv.lock` and no Struo pins, Struo prefers compatible versions from the public
PyPI registry in that file. It obtains wheel hashes from PyPI. Subsequent locks
use the Struo pins. Struo never writes `uv.lock`.

## Choose extras and conditional dependencies

Put extras in brackets and an environment marker after a semicolon. This
example installs Requests everywhere, adds its SOCKS proxy support on Python
3.11, and installs colorama only on Windows:

```starlark
python_dependencies(
    name = "packages",
    requirements = [
        "pytest==8.4.2",
        "requests==2.32.5",
        "requests[socks]; python_version < '3.12'",
        "colorama; sys_platform == 'win32'",
    ],
)
```

Struo follows extras through transitive dependencies. Here it pins PySocks
with the Python version condition, while Requests itself stays unconditional.
You can request several extras together, such as `httpx[http2,socks]`.
When PyPI's JSON omits dependencies or requested extras, Struo reads the
wheel's metadata to resolve them. An unknown extra stops `struo lock`.
Use `==` for equality in markers. Struo rejects `===` because uv cannot
install pins with that marker. Combine comparisons with `and`, `or` and parentheses. For example,
`sys_platform in 'linux,darwin' and (python_version < '3.12' or platform_machine == 'arm64')`.
Struo checks wheel compatibility for version lists such as
`python_version in '3.12, 3.13'` and wildcard comparisons such as
`python_full_version == '3.12.*'`.
For interpreter markers, Struo compares release numbers as uv does. For
example, `python_full_version < '3.13.0rc1'` selects Python 3.12 but not 3.13.
Use the same lock on each machine. uv evaluates the remaining conditions
when it installs the pinned wheels.

## Pin different versions for different environments

Give each version a marker. For example, use pytest 7 on Python 3.11 and
pytest 8 on Python 3.12 and later:

```starlark
python_dependencies(
    name = "packages",
    requirements = [
        "pytest==7.4.4; python_version < '3.12'",
        "pytest==8.4.2; python_version >= '3.12'",
    ],
)
```

Run `struo lock` once. Both versions go in `struo.lock/pypi/pytest.toml`,
each with its own marker and wheel hashes. Struo also resolves dependencies
of each version. In this example, only pytest 8 pulls in Pygments, so only
Python 3.12 and later install it.

You can also select versions by platform, for example with `sys_platform ==
'win32'` and `sys_platform != 'win32'`. On the first lock, Struo prefers a
shared version when the ranges allow one. Later runs keep each environment's
compatible pin unless you request an update. If incompatible pins overlap, `struo lock` reports the
conflicting environment and leaves the existing pins unchanged.

## Which packages can I use?

Struo selects stable numeric releases compatible with the minimum Python
version for the environment (3.11 by default). It ignores requirements that
apply only below 3.11 and rejects a project that excludes every supported
interpreter. Struo checks both the release's Python range and the wheel's
interpreter tag. For example, a `cp311-cp311` wheel cannot satisfy a Python
3.12 project, but a `cp311-abi3` wheel can. Struo records
hashes for portable and native wheels, including CPython stable ABI (`abi3`)
wheels. It excludes yanked files and source archives.

For example, add `orjson` alongside pytest to test code that imports a native
extension:

```starlark
python_dependencies(name = "packages", requirements = ["pytest>=8,<9", "orjson==3.10.15"])
```

Run `struo lock` once for all platforms. At install time, uv checks which
pinned wheel matches your interpreter, operating system and architecture.
If none matches, the install fails. Choose a release with a wheel for your
platform and run `struo lock` again. Struo never builds PyPI dependencies from source.

Use `==`, `!=`, `>=`, `<=`, `>`, `<` or `~=` with numeric versions. Separate
constraints with commas. Each environment must allow one version per package.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `requirements` | list&lt;string&gt; | no | Read from `pyproject.toml` in resolver inputs | PyPI names with optional extras, version constraints and environment markers. Local paths, URLs and pip options are unsupported |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Set to `["pyproject.toml"]` to read the project manifest on an explicit target without `requirements` |
| `python` | string | no | `python3` or `python` on `PATH` | Interpreter name or path used for installation and testing |

## Providers and verbs

`build` installs the packages and returns a `python_dependency_set` provider.
Pass the target to [`pytest_test`](/reference/prelude/pytest_test) through
`packages`. To retrieve the complete starter, run
`struo query example python_dependencies python-dependencies --format json`.
