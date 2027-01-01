# `shellspec_test`

A `shellspec_test` runs shell tests written for [ShellSpec](https://shellspec.info/). Declare
one to run tests of a command-line program next to your other tests.

## Example

```starlark
shellspec_test(
    name = "cli_e2e",
    srcs = ["spec/**/*_spec.sh"],
    data = ["spec/spec_helper.sh"],
    labels = ["e2e", "shell"],
)
```

```sh
struo test cli_e2e
```

Print the complete starter, with its source files:

```sh
struo query example shellspec_test shellspec-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Measure which product files the specs reach, for the whole target at once. Linux only |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Shell product files to measure |
| `kcov` | string | no | `kcov` | `kcov` command that collects the coverage |
| `shellspec` | string | no | `shellspec` | ShellSpec command |
| `args` | list&lt;string&gt; | no | `[]` | More arguments for ShellSpec |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables for ShellSpec |
| `data` | list&lt;string&gt; | no | `[]` | Other files the specs need, such as helpers |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no |  | Timeout in milliseconds |

The `.shellspec` and `.shellspec-local` files in the workspace root are inputs too. When one of
them is a link or anything else but a regular file, Struo passes neither to the test and does
not cache the run. Name such options, and the files they load, in `data`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `script_action`, `apple_linkable`, `apple_application`, `struo_test_info` | Targets whose changes should select these tests |

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `default` |

`test-discovery` lists the tests without running them.

## Results

Struo finds tests by reading the spec files for `It` lines with a single-quoted description.
Each gets an ID from its file and line, so two tests may share a description, and an ID changes
when its line moves.

The cases are marked as passed when ShellSpec succeeds and as unknown when it fails. The log
shows which example failed or was skipped. Parameterized examples and skips are not counted one
by one.

[Testing and Scheduling](/guide/graph/testing) explains how to select, retry, and inspect tests.

## Coverage

With `coverage_per_test = True`, Struo measures which files in `coverage_sources` the specs
reach. It measures the whole target as one unit, including setup and teardown, and does not
split the result by example. You need Linux, Python 3, Bash, kcov, and strace.

Coverage is complete only when every example passes and the specs start no external commands.
Specs that call Bash functions directly work. Specs that run a program do not, and Struo keeps
selecting them through the graph.

`struo test --coverage-report` publishes the result. Selecting tests with it also needs
`struo query test-plan --coverage-selection`, which gives an approximate plan. Without that
option, selection does not change.
