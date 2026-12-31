# Tuist

If CI has built a result you need, download it to your laptop instead of rebuilding it. Choose the same [Tuist](https://tuist.dev/?utm_source=struo.run&utm_medium=referral&utm_campaign=cross-site&utm_content=docs-tuist-provider) project as the cache on both machines. You can also follow runs in your browser.

To run build steps on Tuist workers, request remote execution for your account. Workers may run a step more than once, so send only work that's safe to repeat.

::: cards
- checkup_list [Prepare a Tuist configuration](/reference/manifest#tuist-settings): Review the capabilities and permissions your project needs.

  Read https://struo.run/docs-markdown/guide/infrastructure/tuist for the exact steps. Draft a local configuration for an existing Tuist project using placeholder account and project names. Keep changes local and reversible; use no real secrets, remote writes, provisioning, sign-ins, struo connect, publication, or remote execution. Verify the cache selection refers to the declared infrastructure and review any proposed workers against the documented platform, duration, network, and repeatability limits. Leave publish-on-build disabled. Report the diff and separate checks completed locally from the cache-sharing and live-run checks that require an authorized connection later.
:::

<!-- reference -->

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | On [Linux](#run-actions-on-tuist-workers) and [macOS](#run-actions-on-macos-sandboxes), on request |
| Orchestrator for remote builds | [Linux](#run-struo-on-an-orchestrator) |
| Artifact publication | Yes, with [application previews](#publish-application-previews) |
| Live runs | [Yes](#follow-runs-live) |
| Tests | [Selection by coverage](/guide/graph/test-selection#coverage-assisted-selection) and [sharding](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts) |
| Project setup | [`struo connect`](#create-and-connect-a-project) |
| Authentication | [Browser sign-in, OpenID Connect, or an account token](#authentication) |

## Prerequisites

You need a Tuist account. The command below opens the sign-in and can create the
project for you.

## Configuration

### Create and connect a project

Run this in your repository:

```sh
struo connect --provider tuist --create
```

Struo creates a project named after the directory under your personal account and
adds it to your `struo.star`:

```starlark
infrastructure(
    name = "tuist",
    kind = "tuist",
    account = "acme",
    project = "app",
)

use_infrastructure(cache = {"provider": "tuist"})
```

Commit the file. It holds no credentials, and your builds now use the shared
cache on every computer that is signed in.

To use an organization or another name, add `--account acme --project app`. To
connect a project that already exists, leave out `--create`. The
[`struo connect` reference](/reference/cli/connect) has every option.

### Authentication

`struo connect` signs you in. Everyone else on the team signs in once per
computer:

```sh
struo auth login --provider tuist
```

Struo and the Tuist CLI share one session, so skip this if you already ran
`tuist auth login`. `struo auth logout --provider tuist` signs out of both.

### Authenticate automation

On GitHub Actions, let the job identify itself, and Struo signs in without a
stored token:

```yaml
permissions:
  id-token: write
  contents: read
```

CircleCI and Bitrise work the same way once you turn on their identity tokens. In
an [Amp orb](https://ampcode.com/docs/orbs), connect the Amp workspace in your
Tuist account's Integrations settings.

On any other CI service, store a Tuist account token with the `ci` scope group as
`TUIST_TOKEN`. The [settings reference](/reference/manifest#tuist-settings) lists
the other variables.

[Use Struo in CI](/guide/ci) covers the rest of the setup, such as pull requests
that may read shared results but not publish any.

## Usage

### Follow runs live

Struo prints a link when a build or test starts. Open it to follow the run on
Tuist, with its graph, its output, and what came from the cache. If Tuist can't
receive the run, the build continues without the link.

On CI, `struo run` reports the targets it builds first and the one it runs too. It
prints no link, so what the command prints stays the same.

### Run actions on Tuist workers

Tuist enables remote execution per account. Once yours has it, select Tuist for
execution too:

```starlark
use_infrastructure(execution = {"provider": "tuist"})
```

```sh
struo build --remote app
```

Actions run on `linux/amd64` unless they
[ask for a Mac](#mix-linux-and-macos-in-one-build). An action can run twice if a worker restarts, so send only work that is safe to repeat. Actions that
deny network access or need more than ten minutes don't run there.

[Remote Execution](/guide/infrastructure/remote-execution) explains how to prepare
your actions, and the [settings reference](/reference/manifest#tuist-settings) has
the exact limits and how to pin the worker image.

### Mix Linux and macOS in one build

A target can ask for a Mac with
[`exec_properties`](/guide/infrastructure/remote-execution#choose-a-machine-for-each-target).
Tuist enables macOS workers per account.

| Property | Value |
| --- | --- |
| `OSFamily` | `Linux`, the default, or `Darwin` |
| `Arch` | `amd64` on Linux, `arm64` on macOS. You can leave it out. |
| `tuist-memory-gb` | `4`, `8` or `16`. An action that asks for `16` on macOS is refused. |
| `tuist-xcode-version` | An Xcode for a macOS action, such as `27.2` |

macOS actions can't use the network or keep anything outside their outputs.

### Run actions on macOS sandboxes

Actions that need Xcode can run on Tuist's Macs, even when you start the build on
Linux. Access is by invitation. Choose the Xcode version next to the execution provider:

```starlark
use_infrastructure(
    execution = {
        "provider": "tuist",
        "properties": {
            "toolchain_roots": [
                {"xcode-26": {"contents": "/Applications/Xcode_26.6.app/Contents"}},
            ],
            "sandbox": {"xcode": "26.6"},
        },
    },
)
```

`xcode-26` is a [toolchain you declare](/reference/manifest#toolchain-instances)
in the same file. Struo needs a description of that Xcode to prepare a build on a
computer without it. Create the description from a sandbox and commit it:

```sh
struo edit refresh-toolchain-facts xcode-26 --executor tuist
struo build --remote MyFramework
```

Each action that isn't cached gets its own sandbox, which adds a few seconds. If
the build stops with `toolchain_unavailable`, the sandbox has a different Xcode, so
run the first command again.

### Run Struo on an orchestrator

An [orchestrator](/guide/infrastructure/remote-execution#run-struo-next-to-the-workers)
runs Struo on a Tuist Linux sandbox, close to the cache and the workers:

```starlark
use_infrastructure(
    cache = {"provider": "tuist"},
    execution = {"provider": "tuist"},
    orchestrator = {"provider": "tuist"},
)
```

```sh
struo build --remote app
```

Struo creates the sandbox with your Tuist session, which stays on your computer.
Tuist gives each command on the sandbox its own short-lived identity for the cache
and the workers.

The default sandbox has 4 GB of memory and lives for two hours. The
[settings reference](/reference/manifest#tuist-settings) lists what you can change.
Tuist pauses a sandbox soon after its last command, and the next run wakes it.

Sandboxes run `linux/x86_64`. On another platform, such as a Mac, Struo downloads
the `linux/x86_64` build of the release you use from GitHub, checks its SHA-256, and
keeps it for later runs. If you built Struo from source or can't reach GitHub, set
`STRUO_ORCHESTRATOR_BINARY` to a `linux/x86_64` build of the same version.

### Publish application previews

Tuist turns applications you [publish](/guide/infrastructure/artifacts) into
previews that people install from a link:

```starlark
use_infrastructure(artifacts = {"provider": "tuist"})
```

```sh
struo artifact publish MyApplication --track review
```

This works for macOS and simulator applications with ad-hoc signing, and for
Android APKs signed with the debug key, except instrumentation tests. Previews
follow the project's preview visibility. Tuist keeps everything else you publish as
a private download.

## Cleanup

Published artifacts expire after 30 days on hosted Tuist, or after the app-preview
retention period on your own server. Publishing the same artifact again doesn't
bring it back, so keep a copy of anything you need longer.

To stop using Tuist, remove these calls from `struo.star` and
[sign out](#authentication). Results in your local cache stay usable.

## Next steps

- [Use Struo in CI](/guide/ci): share the cache between CI and your team.
- [Remote Execution](/guide/infrastructure/remote-execution): prepare actions to run
  on other computers.
- [Artifacts](/guide/infrastructure/artifacts): package and publish what you build.
