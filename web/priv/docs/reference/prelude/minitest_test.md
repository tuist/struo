# `minitest_test`

A `minitest_test` runs Ruby Minitest files. Each file is one unit that Struo can select,
schedule, and report. Individual test methods are not separate units.

## Example

```starlark
minitest_test(name = "tests", srcs = ["test/**/*_test.rb"])
```

List shared helpers and the files the tests read in `srcs` or `data`.

The Ruby in `ruby` must be able to load `minitest/autorun`. If yours cannot, run
`gem install minitest` with that Ruby.

Print the complete starter, with its source files:

```sh
struo query example minitest_test minitest-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `ruby` | string | no | `ruby` | Ruby interpreter name, absolute path, or workspace-relative path that can load Minitest |
| `config` | list&lt;string&gt; | no | `Gemfile`, `Gemfile.lock` | Dependency and runner configuration inputs |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data and support inputs |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed to each test file |
| `coverage_per_test` | bool | no | `false` | Measure each complete file invocation independently with Ruby Coverage |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product Ruby source globs to instrument |
| `env` | map&lt;string, string&gt; | no | `{}` | Test environment variables. Tests get a private `HOME` unless you set `HOME` here or list it in `env_inherit` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |
| `batching` | string | no | `file` | `file` for one batch per file, or `target` to keep all files together. `case` does the same as `file` |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through test discovery |
| `timeout_ms` | int | no | empty | Optional timeout in milliseconds |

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

The first `struo test` runs the whole target. Later runs can schedule each file on its own and
balance the files by how long they took before. To see the files and run up to four at once:

```sh
struo test tests
struo query test-manifest tests
struo test tests --jobs 4
```

[Testing and Scheduling](/guide/graph/testing) explains how to run one file or only the affected
ones.

## Coverage

With `coverage_per_test = True`, Struo measures which product files each test file reaches, with
Ruby's `Coverage` library. Declare the product files in `coverage_sources`. Ruby's `Coverage`
must support `line_stub`, so that product files no test loads stay in the record.

The result belongs to the test file, not to the methods in it. Measurement bypasses the action
cache. A file that starts a child process or fails has incomplete coverage.
