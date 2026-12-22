# `rspec_test`

[Ruby Specification (RSpec)](https://rspec.info/) tests run through Struo.

## Start Here

Struo resolves the Ruby interpreter and the Ruby Specification runner as
separate tools. Each may be a name on the executable search path, an absolute
path, or a workspace-relative path. A common direct installation is:

```sh
gem install rspec
```

Retrieve the runnable starter when you want a complete declaration and sample
specifications:

```sh
struo query example rspec_test rspec-test-minimal --format json
```

Copy the declaration below into `struo.toml`, adjust `srcs` and the Ruby
environment for the project, then establish discovery and run the file
batches:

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

`rspec_test` invokes the selected Ruby Specification command with its
structured formatter, converts examples into stable target-qualified
identifiers, and writes normalized Struo results. Exact execution passes the
native example identifier back to the runner.

Struo selects the formatter by its fully qualified RSpec class name, so its
reporting option does not look like an application's `--format json` option
to tests that inspect command-line arguments.

The target kind declares Ruby and Ruby Specification as tool requirements.
The runner does not need to be loadable by an unrelated system Ruby
installation.

Automatic batching uses one batch per specification file by default. Set
`batching` to `case` for individual examples, or `target` for one target batch.
A complete discovery run is required before smaller batches are planned.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `ruby` | string | no | `ruby` | Ruby interpreter name, absolute path, or workspace-relative path |
| `runner` | string | no | `rspec` | Ruby Specification runner name, absolute path, or workspace-relative path |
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

## Providers and Verbs

The target emits `struo_test_info` and exposes `test` with the `default`,
`test_results`, and `logs` output groups.

`test-discovery` emits the current example identifiers through native dry-run
collection. Failed collection cannot publish an inventory. Set
`compact_inventory = true` when the configured RSpec 3 runner accepts
`--require` and a custom `--format`, and its discovery does not depend on the
standard JSON formatter. The discovery artifact then contains only native
example IDs. Normal test execution still writes the standard RSpec report.

Opt in to `direct_inventory = true` on Unix if the RSpec runner sets up its own
environment and writes its report synchronously to the absolute `--out` path
it receives. Discovery runs locally in the original workspace, without
sandboxing, and the normalized inventory must fit within 1 MiB. Leave this
option off when discovery depends on setup performed by the configured Ruby
launcher. This option implies compact discovery and does not change exact test
execution.

Opt-in `coverage_per_test` uses the current inventory and measures one exact example
per process, without reusing cached observations. Declare product Ruby paths
in `coverage_sources`. Ruby Coverage must support `line_stub` so unloaded
sources remain in the zero-hit instrumented universe. Child processes,
skipped examples and failed runs cannot establish complete checkpoints.

## Example

```toml
[[target]]
name = "tests"
kind = "rspec_test"
srcs = ["spec/**/*_spec.rb"]

[target.attrs]
env_inherit = ["GEM_HOME", "GEM_PATH"]
```

List helper files and other runtime inputs in `data` when they are outside the
source patterns.
