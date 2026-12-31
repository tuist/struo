# Remote Execution

Move heavy builds off your laptop or use an operating system you don't have. With a remote computer (a worker) configured, add `--remote` to your build command, for example `struo build --remote your_target`.

Check which files and tools the build needs first. The worker receives only the inputs you declare. If a remote step fails, the build fails without retrying that step on your laptop.

::: cards
- checkup_list [Check remote readiness locally](/reference/infrastructure/execution): Review inputs, worker tools, and repeatability before uploading anything.

  Read https://struo.run/docs-markdown/guide/infrastructure/remote-execution for the exact steps. Ask which target or script I want to prepare, then inspect its declared inputs, outputs, tools, environment, timeout, and side effects. Draft only local, reversible changes with placeholder infrastructure names. Use no real secrets, remote writes, provisioning, remote execution, or orchestrator commands. Verify every project file the action reads is declared and that the intended worker can supply the required tools. Run a local check only if it cannot publish, access secrets, or change external state. Report evidence, repeatability concerns, and checks that still require an authorized worker.
:::

<!-- reference -->

An [infrastructure provider](/guide/infrastructure/#available-providers) supplies the computers, called workers. You keep using the same commands and add `--remote`.

## Select a provider for execution

Describe the provider in the `struo.star` at the root of your repository, then
select it for both the shared cache and execution. This example uses a server that
speaks the [Bazel Remote Execution API](/guide/infrastructure/reapi):

```starlark
infrastructure(
    name = "workers",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    auth = {"kind": "bearer", "token_env": "REMOTE_TOKEN"},
    platform = {"OSFamily": "linux"},
)

use_infrastructure(
    cache = {"provider": "workers"},
    execution = {"provider": "workers"},
)
```

`workers` is a name you choose. Workers read their input files from the cache, so
use the same provider for both. Each provider's page lists its own settings and
how to sign in.

## Run graph actions remotely

Add `--remote` to a build or test:

```sh
struo build --remote your_target
struo test --remote --all
```

Struo checks the cache first and sends only the actions that miss. The outputs
arrive in the same place as after a local build, and other computers that share
the cache can reuse them.

A remote action uses the tools installed on the worker, not the ones on your
computer. If a command isn't found, choose a worker image that includes it.

When a remote action fails, or the provider has a problem, the build fails. Struo
doesn't run the action on your computer instead. Run the command without
`--remote` to do that.

## Choose a machine for each target

One build can use several operating systems. Say what a target needs with
`exec_properties`, and a [Tuist](/guide/infrastructure/tuist) or
[REAPI](/guide/infrastructure/reapi) provider runs its commands on a machine that
has it. Other providers have one kind of machine, so a target that sets
`exec_properties` fails there.
This Mac target reads a file that Linux wrote, and Linux reads what it builds:

```starlark
genrule(
    name = "source",
    outs = ["main.swift"],
    cmd = "echo 'print(\"Hello\")' > $@",
)

genrule(
    name = "app",
    srcs = ["source"],
    outs = ["hello"],
    cmd = "xcrun swiftc $< -o $@",
    exec_properties = {"OSFamily": "Darwin", "Arch": "arm64"},
)

genrule(
    name = "checksum",
    srcs = ["app"],
    outs = ["hello.sha256"],
    cmd = "sha256sum $< > $@",
)
```

```sh
struo build --remote checksum
```

The names and values are the platform properties of the Remote Execution API, such
as `Darwin` for macOS. Values are plain strings: `select` doesn't work here. They
replace the provider's own `platform` entries of the same name, and another
`OSFamily` also drops the provider's `Arch`. Targets that a target generates run on
the same kind of machine.

Only the target's own commands move. Struo still reads the build files on your
computer, and a target listed in `tools` is built for the machine it asks for
itself. A Mac target can't run a tool that was built on Linux.

`exec_properties` says where a command runs.
[`--config os=`](/guide/graph/configuration) says what a target is built for, and
doesn't move it to another machine. Without `--remote`, a target that asks for
another system fails instead of running on your computer.

## Run commands and scripts remotely

Run one command on a worker:

```sh
struo exec --remote -- node --version
```

A script with `struo` headers names its provider in a `remote` line. This one
installs packages with [npm](https://www.npmjs.com/):

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "../package.json"
# struo input "../package-lock.json"
# struo output "../node_modules"
# struo cwd ".."
# struo remote "workers"

npm clean-install --no-audit --no-fund
```

A worker receives only the files a script declares as `input`, so a file you
forgot to list is missing there.

Put slow setup in its own script. The test script below needs the install script
and uses its output:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo needs "./install.sh"
# struo input "../src"
# struo input "../tests"
# struo output "../reports"
# struo cwd ".."
# struo remote "workers"

./node_modules/.bin/vitest run \
  --reporter=json \
  --outputFile=reports/vitest.json
```

Changing a test now reruns only the tests. Changing the lockfile also reruns the
installation.

## Choose where to run per invocation

Without `--remote`, `struo build`, `struo test`, and `struo exec` run on your
computer. To use a different provider from your `struo.star` for one command, name
it:

```sh
struo build --remote --compute other-workers your_target
```

Struo caches results separately for each provider, so the first run on a new one
does all the work again.

## What happens to each action

For every remote action that isn't cached, Struo:

1. Uploads the declared input files. The worker services listed below skip larger files that the shared cache already has.
2. Runs the command on a worker with the declared working directory, environment
   variables, and timeout. Your provider credentials are not passed to it.
3. Downloads the declared outputs after the command succeeds.

A command can stay quiet for as long as its timeout allows. An upload or download
that makes no progress for 30 seconds fails.

| Worker service | Reuses larger inputs already in the cache |
| --- | --- |
| [Tuist Linux workers](/guide/infrastructure/tuist#run-actions-on-tuist-workers) | Yes |
| [Remote Execution API servers](/guide/infrastructure/reapi) | Yes |

Remote actions use little memory on your computer.
[Memory limits](/guide/local-execution/memory-limits) cover the actions that run
locally.

## Latency

Struo schedules every action from the computer that runs it, so an action that
reads another action's output waits for the network between Struo and the
service. On the worker services listed above, a small
uncached action in such a chain takes about three round trips: one to upload
its inputs while Struo looks for a cached result, one to run it, and one to
read its outputs. Actions that do not depend on each other share that wait.

Outputs also travel through the computer that runs Struo, once to download and
once to publish. The worker keeps them, so an action that reads them uploads
nothing again.

Within one target, Struo starts the next actions while the outputs they read
are still downloading, because the service names those outputs as soon as an
action finishes. This applies to cacheable commands that need no local
toolchain, secrets, or inherited environment, and only while the service has a
free execution slot. If the files that arrive lead to a different action, Struo
runs that one instead, and the early run costs an extra execution.

Run Struo in the same region or network as the service when builds have long
chains of short actions or large intermediate outputs. The distance matters
little when each action runs for much longer than a few round trips. The next
section does this from your own computer.

## Run Struo next to the workers

An orchestrator is a small machine close to the workers that runs Struo for you.
Struo copies your Git worktree there, plans the build there, and shows the output
as if it ran on your computer. The build's round trips then stay inside the
provider's network.

Choose an infrastructure provider that supports orchestrators in `struo.star`:

```starlark
use_infrastructure(orchestrator = {"provider": "team"})
```

`team` names infrastructure you have declared. See the [provider directory](/guide/infrastructure/#available-providers) for support and provider-specific setup.

Remote builds and tests now run from the orchestrator, with the same commands as
before:

```sh
struo build --remote your_target
struo test --remote your_tests
```

The outputs that changed come back to `.struo/out`, after a failed build too. The
exit code is the command's own, and Ctrl-C stops the command on the orchestrator.

Struo keeps the orchestrator for the next run, which sends only the files that
changed. Runs in the same worktree take turns.

To run one build from your computer instead, add `--no-orchestrator`:

```sh
struo build --remote --no-orchestrator your_target
```

Do the same in CI jobs that already run close to the workers. A new CI machine
would otherwise start a new orchestrator for each job.

Test runs that use `--plan`, `--shard-plan`, `--coverage-report`, or
`--coverage-selection` always run from your computer.

### What is sent

The orchestrator gets the files as they are on your disk, including uncommitted
and untracked ones. Files that Git ignores stay on your computer.

Struo also holds back untracked files whose names suggest a credential, such as
`.env` or `*.pem`, and tells you which. Files you committed are always sent,
whatever their name.

### Run any command there

`struo exec --orchestrator` runs a command of your choice on the same machine. The
command can't read from your terminal.

```sh
struo exec --orchestrator -- ./integration-test.sh
```

Files it creates stay on the orchestrator. Name the ones you want back, relative to
the project root. To send a file that Struo held back, name it too:

```sh
struo exec --orchestrator --send .env --copy-back reports -- ./integration-test.sh
```

Add `--delete-orchestrator` to delete the machine when the command ends.

## Next steps

- [Available providers](/guide/infrastructure/#available-providers): choose where
  your actions run.
- [Script Inputs and Outputs](/guide/scripted/caching): declare every input a
  script needs before you send it to a worker.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
- [Execution provider contract](/reference/infrastructure/execution): see what a
  provider must do, if you operate one.
