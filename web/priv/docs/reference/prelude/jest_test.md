# `jest_test`

A `jest_test` runs JavaScript and TypeScript tests with Jest. Declare one for each package with Jest
tests. Jest has to be installed in the package, or its `jest` command has to be on your `PATH`.

## Example

```starlark
jest_test(name = "tests", srcs = ["tests/**/*.test.js"])
```

Put setup files, transforms, snapshots, and other files the tests read in `data`.

```sh
npm install --save-dev jest
struo test tests
```

Print the complete starter, with its source files:

```sh
struo query example jest_test jest-test-minimal
```

After a first complete run, Struo knows the single tests and can split them into batches.
[Run Tests](/guide/graph/testing) shows how to run one test or only the tests a change affects.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js executable name, absolute path, or workspace-relative path |
| `runner` | string | no | automatic | Package-relative Jest entry point or installed command. Struo prefers `node_modules/jest/bin/jest.js`, then searches for `jest` |
| `config` | list&lt;string&gt; | no | package and lock files | Dependency and runner configuration inputs |
| `dependencies` | list&lt;string&gt; | no | `node_modules/**/*` | Files of installed packages that the tests need. Write it as `attrs = {"dependencies": [...]}`, because `dependencies` is also a field of every target |
| `data` | list&lt;string&gt; | no | `[]` | Setup, transform, snapshot, and runtime inputs |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Patterns to leave out of `srcs` and `data`, relative to the package |
| `args` | list&lt;string&gt; | no | `[]` | Additional Jest arguments |
| `coverage_per_test` | bool | no | `false` | Measure which code each test runs. See [coverage of each test](#coverage-of-each-test) |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source files to measure. Required with `coverage_per_test` |
| `env` | map&lt;string, string&gt; | no | `{}` | Test environment variables. Tests get a private `HOME` unless you set `HOME` here or list it in `env_inherit` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |
| `unit` | string | no | `case` | `case` reports single tests. `suite` reports the target as one unit. See [tests with the same name](#tests-with-the-same-name) |
| `batching` | string | no | `file` | What one batch holds: `file`, `case`, or `target`. See [batches](#batches) |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no | empty | Optional timeout in milliseconds |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | any target | Targets whose changes select these tests |

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

## How Jest runs

Struo uses the Jest installed in the package and otherwise the `jest` command. Each test is
identified by its file and full name. To run one, Struo passes the file and a pattern that matches
exactly that name.

Struo turns off Jest's own cache. When `runner` is Jest's entry point, it also hides the workspace's
`.struo` directory from Jest, so copies of packages there don't clash with yours. Your
`modulePathIgnorePatterns` still apply. A configuration with several projects that set their own
patterns, and a `runner` that wraps Jest, stay as they are.

## Batches

Struo runs one batch per test file. Set `batching` to `case` for one batch per test, or to `target`
for one batch in total. Smaller batches need a complete run first.

A change to a file in `srcs`, `config`, `data`, or `dependencies` selects the target in
`struo query affected-tests`. Struo reuses a passing result while these files stay the same.

## Tests with the same name

When two tests in a file have the same full name, Struo reports the whole target as one unit. The run
doesn't fail for that, and it still fails when a test does. Every assertion is in Jest's JSON report,
and the totals are in `runner.metadata.native_summary`. Struo then can't list, select, or split single
tests, and it caches passing results of the whole target. A run that you filtered yourself fails
instead. Set `unit = "suite"` to always report the target as one unit.

## Coverage of each test

With `coverage_per_test = True`, Struo runs each test on its own and records the code it reaches, so
that [test selection](/guide/graph/test-selection#coverage-assisted-selection) can leave out tests that
a change doesn't affect. List the code to measure in `coverage_sources`. Files there that no test runs
are reported as not covered.

Coverage is incomplete for a test that fails, is skipped, shares its name with another one, or starts a
process or worker thread, and for files that couldn't be measured. Struo keeps selecting such a test
by its dependencies. This mode doesn't work with `unit = "suite"`.
