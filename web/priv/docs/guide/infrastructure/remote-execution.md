# Remote Execution

Run Struo build graph actions, commands, and annotated scripts on
[Tuist](/guide/infrastructure/tuist) workers or any
[Bazel Remote Execution API](/guide/infrastructure/reapi) service, with inputs,
outputs, and caching declared in your repository.

The action stays the boundary: your repository declares what an action reads,
runs, and produces, and the provider only supplies the environment it runs in.
Cache hits never reach the provider.

## Select a provider for execution

Bind the same infrastructure to caching and execution in the repository root
`struo.toml`. For Tuist:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"

[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"
```

Remote execution must be enabled for the Tuist account. See the
[Tuist guide](/guide/infrastructure/tuist#run-actions-on-tuist-workers) for
authentication, worker images, and macOS sandboxes.

For a Bazel-compatible service, such as BuildBuddy, EngFlow, or NativeLink:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"
auth = { kind = "bearer", token_env = "REMOTE_TOKEN" }
platform = { OSFamily = "linux" }

[infrastructure.cache]
provider = "bazel"

[infrastructure.execution]
provider = "bazel"
```

See [Bazel Remote Execution API](/guide/infrastructure/reapi) for every field.

## Run build graph actions remotely

Declared build graphs dispatch each uncached command action to the selected
provider:

```sh
struo build --remote your_target
struo test --remote --all
```

Struo keeps dependency scheduling on your computer, and graph analysis must
select tools that exist in the worker image. Tuist workers read inputs from
and write outputs to the project cache, so later builds and other machines
reuse the results.

## Run commands and scripts remotely

With Tuist, `struo exec --remote` and annotated scripts need a pinned worker
image, because they do not ask the service which image it runs. Add
`execution_image` to the Tuist infrastructure:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"
execution_image = "sha-..."
```

Then run a literal command:

```sh
struo exec --remote -- node --version
```

Annotated scripts select a provider with `# struo remote "<name>"`. Treat
dependency installation and testing as separate actions. This install script
uses [npm](https://www.npmjs.com/), reads the package manifests, and produces
`node_modules`:

```sh
#!/bin/sh
# struo input "../package.json"
# struo input "../package-lock.json"
# struo output "../node_modules"
# struo cwd ".."
# struo remote "tuist"

npm clean-install --no-audit --no-fund
```

The test script depends on that action and consumes its output:

```sh
#!/bin/sh
# struo needs "./install.sh"
# struo input "../src"
# struo input "../tests"
# struo output "../reports"
# struo cwd ".."
# struo remote "tuist"

./node_modules/.bin/vitest run \
  --reporter=json \
  --outputFile=reports/vitest.json
```

The worker image supplies Node.js, npm, and basic operating-system tools; the
install action supplies the exact repository dependencies, including
package-manager symbolic links and executable modes. A lockfile change reruns
installation. A source or test change reruns only the test action.

## Choose where to run per invocation

Omit `--remote` to run on the current computer. `--compute <provider>` with
`--remote` selects a different named execution provider for one command.

A named infrastructure with `kind = "local"` selects native execution with its
usual sandbox and network policies. Provider names are part of action identity,
so results from different providers, or from a `local` binding, are cached
separately.

## What happens to each action

For every uncached remote action, Struo:

1. Uploads only the declared input files and directories that the project
   cache does not already hold, with executable modes and symbolic links that
   resolve inside declared inputs.
2. Asks the service to run the declared arguments on a worker with the
   declared working directory, selected environment variables, and timeout.
3. After a successful exit, reads the declared outputs back from the cache by
   digest and validates them before installing them locally.

This follows [Bazel remote execution](https://bazel.build/remote/rbe). Provider
access keys configure the transport only. They are not placed in the action
environment or included in the action identity.

## Budget memory

`--memory-limit` bounds how much work Struo admits at once on your computer.
Each local action reserves its declared memory estimate, 250 MiB by default. A
remote action reserves a fixed amount of local memory for packaging and
transfers; the service schedules the worker's own CPU and memory. These budgets apply
within one Struo invocation, not across invocations or accounts.

## Limitations

- Struo never falls back to another executor when a command or the
  infrastructure fails.
- Transfers that make no progress for 30 seconds fail. A quiet command is not a
  stalled transfer.
- Locally, `--network deny` needs Linux 5.11 or later with seccomp; Struo
  refuses the action when it cannot enforce the denial.

See [Tuist limits](/guide/infrastructure/tuist#limits-and-cleanup) for worker
concurrency and output rules.

## Next steps

- [Tuist](/guide/infrastructure/tuist), to connect a project and enable
  workers or macOS sandboxes.
- [Artifacts](/guide/infrastructure/artifacts), to publish the immutable
  products of your builds.
- [Execution provider contract](/reference/infrastructure/execution), for the
  exact boundary a provider must satisfy.
