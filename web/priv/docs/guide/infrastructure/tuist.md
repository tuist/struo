# Tuist

[Tuist](https://tuist.dev/?utm_source=struo.run&utm_medium=referral&utm_campaign=cross-site&utm_content=docs-tuist-provider) is a hosted infrastructure provider for Struo. Connect your repository to a Tuist project, and your team and CI share one cache and can follow each run in the browser. If your builds need more power or another operating system, they can also run on computers that Tuist provides.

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
`TUIST_TOKEN`. The [settings](#settings) list
the other variables.

[CI](/guide/ci) covers the rest of the setup, such as pull requests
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

[Remote execution](/guide/infrastructure/remote-execution) explains how to prepare
your actions, and the [settings](#settings) have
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

These Macs have no network access and keep nothing outside an action's outputs. An action that
asks for network access to be denied still fails on them, because only
[macOS sandboxes](#run-actions-on-macos-sandboxes) accept that request.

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
[settings](#settings) list what you can change.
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

## Settings

Fields of an infrastructure with `kind = "tuist"`:

| Field | Meaning |
| --- | --- |
| `account` | The Tuist account that owns the project. |
| `project` | The Tuist project. Use the same one for the cache and for execution. |
| `execution_image` | The Linux worker image to require, such as `"sha-..."`. Without it, Struo uses the image Tuist currently runs, and actions run again after Tuist updates it. With it, builds fail instead. |

Fields of `use_infrastructure(execution = {"properties": {"sandbox": {...}}})`, which
selects macOS sandboxes instead of Linux workers:

| Field | Meaning |
| --- | --- |
| `xcode` | Exact Xcode version, from those Tuist offers. Defaults to Tuist's default. |
| `os` | macOS release, such as `macos-26`, when Tuist offers that Xcode on several. |
| `memory_gb` | Sandbox memory: 8, 16 or 24. |
| `lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 60. |

Fields of `use_infrastructure(orchestrator = {"properties": {...}})`, which sizes the
Linux sandbox used as the
[orchestrator](/guide/infrastructure/remote-execution#run-struo-next-to-the-workers):

| Field | Meaning |
| --- | --- |
| `memory_gb` | Sandbox memory: 4, 8 or 16. Defaults to 4. |
| `lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 120. |

Environment variables:

| Variable | Meaning |
| --- | --- |
| `TUIST_TOKEN` | An account token to sign in with. The `ci` scope group covers the cache and live runs. For single scopes, the cache needs `project:cache:read` and `project:cache:write`, and live runs need `project:runs:write`. |
| `TUIST_OIDC_TOKEN` | An OpenID Connect identity token, for runners where Struo can't find one itself. It finds one on GitHub Actions, CircleCI, Bitrise, and in Amp orbs. |
| `TUIST_OIDC_ACCOUNT` | The Tuist account to use when the identity is connected to several. |
| `TUIST_CACHE_ENDPOINT` | Replaces the shared cache address, for a machine that reaches Tuist through another one. Remote workers must read from the same cache. |
| `TUIST_EXECUTION_ENDPOINT` | Replaces the remote execution address. |
| `STRUO_ORCHESTRATOR_BINARY` | The `linux/x86_64` Struo that is sent to the orchestrator, with the toolchain guards beside it. By default Struo sends itself, or on another platform downloads that build of its own release. Needed there for a Struo you built from source. |
| `STRUO_WORKER_TOOLCHAIN_GUARD` | The Apple silicon build of the toolchain guard, which macOS sandboxes need. Struo releases include it, so set this only for a Struo you built from source or for an [SDK](/reference/sdk#pinned-toolchains). |

Rules for remote actions:

| | Linux workers | macOS sandboxes |
| --- | --- | --- |
| Platform | `linux/amd64` | The selected macOS and Xcode |
| Denied network access | Fails | Works |
| Timeout | At most ten minutes | At most `lifetime_minutes` |
| Changed storage of symbolic links in outputs | Fails | Fails |

An action on a Linux worker that sets no `PATH` gets
`/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`. When all workers
are busy, it waits for up to fifteen minutes. When its command fails, Struo still
downloads the outputs it wrote. Tuist can run an action more than once, for
example after a restart.

A published artifact and its dependencies can be up to 20 GiB.

## Cleanup

Published artifacts expire after 30 days on hosted Tuist, or after the app-preview
retention period on your own server. Publishing the same artifact again doesn't
bring it back, so keep a copy of anything you need longer.

To stop using Tuist, remove these calls from `struo.star` and
[sign out](#authentication). Results in your local cache stay usable.

## Read next

- [CI](/guide/ci): share the cache between CI and your team.
- [Remote execution](/guide/infrastructure/remote-execution): prepare actions to run
  on other computers.
- [Artifacts](/guide/infrastructure/artifacts): package and publish what you build.
