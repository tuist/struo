# `blood_test`

Tests of a Blood package.

## Description

Runs `blood test` on one package and reports each test. [`blood_workspace`](/reference/prelude/blood_workspace) creates it, so you don't declare it
yourself. A package without
tests passes with no results.

Tests run in the root of a copy of the workspace that holds only the packages they use.
They can read every file of their own package. `HOME` and `TMPDIR` are empty directories
outside the project, and Struo removes them afterwards. The environment holds only what
`env` sets. A passing result is reused until one of these inputs changes.

Struo splits its memory between the tests that run at once, and testing a large program
can take more than 1 GB. Run fewer at once with `struo test --jobs 4` if your
computer runs out.

Tests need the platform they are built for, so `--config` with another platform fails.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Name in `package.blood` |
| `dir` | string | no | workspace root | Directory of the package |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Files in `srcs` that can't affect the result |
| `clang` | string | no | newest on `PATH` | Name or path of Clang, 16 or newer |
| `data` | list&lt;string&gt; | no | `[]` | Files outside the package that the tests read. Set it with `test_data` on the workspace |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables. Set them with `test_env` on the workspace |
| `labels` | list&lt;string&gt; | no | `[]` | Labels for choosing tests |
| `timeout_ms` | int | no |  | Time limit for all tests of the package |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `blood_toolchain`, `blood_packages` | The compiler, and packages from outside the project |

## Verbs

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |

See [Run Tests](/guide/graph/testing) for how to read results and repeat a test.
