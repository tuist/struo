# Remote Execution

Remote execution runs build steps, tests or scripts on another computer, called a worker. Use it when a step needs more resources than your laptop has or requires a different operating system.

For example, from Linux you can ask a Mac worker to compile an app and get the binary back. A [shared cache](/guide/ci) can save you the compilation next time, but it can't run the compiler for you.

::: cards prompt
- checkup_list [Remote build options](/reference/cli/build): Check what a worker needs before sending files.

  Could this step run on a remote worker? Ask which target or script I mean if I haven't named one. Compare the files it reads and writes with its declarations. Check the tools, platform, environment and timeout it needs. Flag anything unsafe to repeat or send to another machine.

  Show the smallest local diff for missing declarations. Separate what you verified from what still needs a worker. Don't run project code, read secrets, upload files, provision machines or start remote work.

  Read https://struo.run/docs-markdown/guide/infrastructure/remote-execution for the worker and file transfer rules.
:::

<!-- reference -->

## Select a provider for execution

Choose an [infrastructure provider](/guide/infrastructure/#available-providers) that supplies workers with the tools your commands need. Choose steps that are safe to repeat, since a worker service may run a command more than once.

In `struo.star` at the root of your repository, select the provider for both the shared cache and execution. This example uses a server that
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

`workers` is a name you choose. With this protocol, workers read their inputs from the cache, so use the same server for both. Supply `REMOTE_TOKEN` through your environment.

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

Use `exec_properties` to choose a worker for a target. This needs a provider that supports selecting workers by platform.

Here Linux generates a source file, a Mac compiles it, and Linux computes a checksum of the binary:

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

A script can request a worker even without `--remote`. Save this example as `sort.sh` next to `names.txt`. The `remote` header selects the provider named `workers`:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"
# struo remote "workers"

LC_ALL=C sort names.txt > sorted.txt
```

Inspect the declarations first:

```sh
struo query script sort.sh
```

When you're ready to send the input, run `struo exec -- sh sort.sh`. The worker needs `sh` and `sort`. It receives `names.txt` and returns `sorted.txt`. If you leave a file out of the [declared inputs](/guide/scripted/caching), the worker won't have it.

## Choose where to run per invocation

To override the configured worker provider for one invocation, name another provider from `struo.star`:

```sh
struo build --remote --compute other-workers your_target
```

Changing providers can cause a [cache miss](/guide/memory/evidence). To run a script locally, check its `remote` header as well as the command line.

## What happens to each action

For every remote action that isn't cached, Struo:

1. Uploads the declared inputs, including any outputs it needs from earlier steps.
2. Runs the command on a worker with the declared working directory, environment
   variables, and timeout. Your provider credentials are not passed to it.
3. Downloads the declared outputs after the command succeeds.

A command can stay quiet for as long as its timeout allows. An upload or download
that makes no progress for 30 seconds fails.

## Latency

Sending files to a worker can take longer than running a short command locally. For builds with many short steps that depend on each other, run Struo close to the workers. Independent steps can overlap while they wait for the network.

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

Files it creates stay on the orchestrator. Name the ones you want back, relative to the project root:

```sh
struo exec --orchestrator --copy-back reports -- ./integration-test.sh
```

Use [`--send`](/reference/cli/exec) only after checking the contents of any file Struo held back.

Add `--delete-orchestrator` to delete the machine when the command ends.

## Next steps

- [Available providers](/guide/infrastructure/#available-providers): choose where
  your actions run.
- [Script Inputs and Outputs](/guide/scripted/caching): declare every input a
  script needs before you send it to a worker.
- [Use Struo in CI](/guide/ci): share results between CI and your team.
- [Execution provider contract](/reference/infrastructure/execution): see what a
  provider must do, if you operate one.
