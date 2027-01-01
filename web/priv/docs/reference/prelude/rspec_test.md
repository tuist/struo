# `rspec_test`

An `rspec_test` runs Ruby specs with [RSpec](https://rspec.info/). Struo records each example,
so you can run one example, split a suite into batches, or run only the affected specs. Declare
one for each group of specs that share settings.

## Example

```starlark
rspec_test(
    name = "tests",
    srcs = ["spec/**/*_spec.rb"],
    env_inherit = ["GEM_HOME", "GEM_PATH"],
)
```

List helper files and other files the specs read in `data` when `srcs` does not match them.

Struo finds Ruby and the `rspec` command separately. Install RSpec with `gem install rspec`, or
point `runner` at the command in your project.

Print the complete starter, with its source files:

```sh
struo query example rspec_test rspec-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `ruby` | string | no | `ruby` | Ruby interpreter name, absolute path, or workspace-relative path |
| `runner` | string | no | `rspec` | RSpec command name, absolute path, or workspace-relative path |
| `compact_inventory` | bool | no | `false` | Collect only example IDs during discovery with an RSpec 3 runner that supports custom formatters |
| `direct_inventory` | bool | no | `false` | Run compact RSpec 3 discovery directly in the workspace, without the Ruby adapter |
| `config` | list&lt;string&gt; | no | `Gemfile`, `Gemfile.lock` | Dependency and runner configuration inputs |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data and support inputs |
| `args` | list&lt;string&gt; | no | `[]` | Additional runner arguments |
| `coverage_per_test` | bool | no | `false` | Measure each example independently with Ruby Coverage |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product Ruby source globs to instrument |
| `env` | map&lt;string, string&gt; | no | `{}` | Test environment variables. Tests get a private `HOME` unless you set `HOME` here or list it in `env_inherit` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variables inherited by name |
| `batching` | string | no | `file` | Automatic granularity: `file`, `case`, or `target` |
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

The first `struo test` runs the whole target and records its tests. Later runs can use that list
to split the work and to run single tests. To see the list and run up to four batches at once:

```sh
struo test tests
struo query test-manifest tests
struo test tests --jobs 4
```

One batch holds one spec file by default. Set `batching` to `case` for one batch per example, or
to `target` to keep everything together. Struo needs one complete run before it splits the work.

Struo names its report format by class, so specs that inspect command-line arguments do not see
an extra `--format json`.

[Testing and Scheduling](/guide/graph/testing) explains how to run one test or only the affected
ones.

## List examples faster

`test-discovery` lists the examples with RSpec's dry run. When listing fails, there is no list.
Two attributes make it cheaper, and neither changes how examples run:

- `compact_inventory = True` lists only the example IDs. It needs RSpec 3, a runner that accepts
  `--require` and a custom `--format`, and specs that don't rely on the JSON format while they
  are listed.
- `direct_inventory = True` also skips Struo's Ruby helper and runs the runner directly in your
  workspace, without a sandbox. It works on Unix when the runner sets up its own environment and
  writes its report to the absolute `--out` path before it exits. The list can be at most 1 MiB.
  Leave it off when listing depends on what your Ruby launcher sets up.

## Coverage

With `coverage_per_test = True`, Struo runs each example in its own process and measures which
product files it reaches, with Ruby's `Coverage` library. List the product files in
`coverage_sources`. Ruby's `Coverage` must support `line_stub`, so that product files no example
loads stay in the record.

Nothing comes from the action cache. An example that starts a child process, fails, or is
skipped has incomplete coverage.
