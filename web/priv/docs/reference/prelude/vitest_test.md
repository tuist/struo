# `vitest_test`

A `vitest_test` runs JavaScript and TypeScript tests with Vitest. Struo records each test, so
you can run one test, split a suite into batches, or run only the affected tests. Declare one
for each group of tests that share settings.

## Example

```starlark
vitest_test(name = "tests", srcs = ["tests/**/*.test.js"])
```

Install Vitest in the package first. Struo uses `node_modules/vitest/vitest.mjs`, and otherwise
a `vitest` command on `PATH`.

Print the complete starter, with its source files:

```sh
struo query example vitest_test vitest-test-minimal
```

Run `npm install` in it before you test.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `node` | string | no | `node` | Node.js executable name, absolute path, or workspace-relative path |
| `runner` | string | no | automatic | Package-relative Vitest entry point or installed command. Struo prefers `node_modules/vitest/vitest.mjs`, then searches for `vitest` |
| `config` | list&lt;string&gt; | no | package and lock files | Dependency and runner configuration inputs |
| `dependencies` | list&lt;string&gt; | no | `node_modules/**/*` | Installed runner and package files required during execution |
| `data` | list&lt;string&gt; | no | `[]` | Setup, transform, snapshot, and runtime inputs |
| `args` | list&lt;string&gt; | no | `[]` | Additional Vitest arguments |
| `coverage_per_test` | bool | no | `false` | Measure each exact case with native V8 coverage |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs to instrument, required for coverage selection |
| `env` | map&lt;string, string&gt; | no | `{}` | Test environment variables. Tests get a private `HOME` unless you set `HOME` here or list it in `env_inherit` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |
| `unit` | string | no | `case` | `case` for unique case identities with automatic whole-target fallback on duplicates; `suite` to always disable case selection and sharding |
| `batching` | string | no | `file` | Automatic granularity: `file`, `case`, or `target` |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no | empty | Optional timeout in milliseconds |

List setup files, transforms, snapshots, and other files the tests read in `data`. A change to a
file in `srcs`, `config`, `data`, or `dependencies` selects the target in
`struo query affected-tests`, and so does a change in a target listed in `deps`.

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
`target` to keep everything together. Struo needs one complete run before it splits the work.

Vitest's own cache is off. Struo caches successful results and reuses them while the inputs stay
the same. [Testing and Scheduling](/guide/graph/testing) explains how to run one test or only
the affected ones.

## Tests with the same name

Struo names a test by its file and full name. When two tests in a file share a name, Struo
reports the whole target as one suite instead. The totals are in
`runner.metadata.native_summary`, every assertion stays in Vitest's JSON report, and any failure
fails the suite. Later runs cannot list, select, or split the tests, but successful results are
still cached. A run that selects tests fails when names repeat.

Set `unit = "suite"` to always report the target as one suite.

## Coverage

With `coverage_per_test = True`, Struo runs each test on its own with one worker and measures
which files in `coverage_sources` it reaches. Install `@vitest/coverage-v8` at the same version
as Vitest. Files that no test reaches stay in the record, and nothing comes from the action
cache.

Coverage is incomplete when a test starts a worker thread or child process, shares its name with
another test, fails, or is skipped, or when a file has no measurements. It does not work with
`unit = "suite"`.
