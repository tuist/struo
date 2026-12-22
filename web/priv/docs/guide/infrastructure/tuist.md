# Tuist

[Tuist](https://tuist.dev/?utm_source=struo.run&utm_medium=referral&utm_campaign=cross-site&utm_content=docs-tuist-provider) gives Struo a shared cache, remote execution on Linux
workers and macOS sandboxes, live run reporting, and artifact publication with application previews.

Configure each capability independently. For CI orchestration, see
[Triggers](/guide/infrastructure/triggers).

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | Linux AMD64 workers, when enabled; single-use macOS sandboxes for actions that need an installed toolchain such as Xcode |
| Artifact publication | Yes, with application previews |
| Live run reporting | Yes |
| Test selection and sharding | [Selection](/guide/graph/testing#coverage-assisted-selection) and [sharding](/guide/graph/testing#distribute-tests-through-tuist) |
| Project setup | [`struo connect`](#create-and-connect-a-project) |
| Authentication | [`struo auth login` or `TUIST_TOKEN`](#authentication) |

## Prerequisites

Use a Tuist account and project. The credential needs access to the operations
you select; remote execution requires account execution capacity and read/write
access to the same project you use for caching. Workers run Linux on AMD64.

## Configuration

### Create and connect a project

Create a Tuist project and bind this repository to it in one command:

```sh
struo connect --provider tuist --create
```

The command signs you in when needed, creates a project named after your
workspace directory under your personal account, and writes the provider and
cache binding described in [Configure the cache](#configure-the-cache) into the
repository root `struo.toml`. Commit the file so teammates and CI use the same
project. It holds no credentials: each machine still
[authenticates](#authentication) before it can read or write the shared cache.

Pass the account and project explicitly when the workspace directory name is not
the project handle you want, or when the project should belong to an
organization:

```sh
struo connect --provider tuist --create --account acme --project app
```

Leave out `--create` to bind a project that already exists. With no account or
project, Struo lists the projects your session can see; it binds automatically
when there is exactly one and asks you to choose when there are several:

```sh
struo connect --provider tuist --account acme --project app
```

Add `--dry-run` to print the binding without creating a project, signing in, or
writing anything. A dry run with `--create` needs an explicit `--account`,
since the account is otherwise only known once the project exists. Pass
`--format json` for a machine-readable result. Re-running the same command is
safe: when the workspace already has a matching binding, Struo reports that it
is connected without rewriting the file or creating a second project. See the
[`struo connect` reference](/reference/cli/connect) for every option.

### Configure the cache

To bind the project by hand instead, add a Tuist provider and cache binding to
the repository root `struo.toml`:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"

[infrastructure.cache]
provider = "tuist"
```

Replace `acme` and `app` with the Tuist account and project that should own the
shared entries.

### Authentication

A machine that is signed in to the Tuist CLI needs no extra step: Struo uses
the session `tuist auth login` keeps for the same server, and refreshes it the
same way the Tuist CLI does. That session carries your full project
permissions, so it covers cache reads, cache writes, live reporting and
artifact publication. Older Tuist CLI releases kept the macOS session in the
Keychain, where Struo cannot read it; update the Tuist CLI and sign in again
if Struo does not find your session.

Otherwise, sign in with Struo:

```sh
struo auth login --provider tuist
```

Struo signs in the way the Tuist CLI does: it shows a short code and opens a
Tuist page in your browser. Approve the sign-in only if the page shows the same
code. The session goes where the Tuist CLI keeps it, so it also signs in the
Tuist CLI. Remove it when the machine should no longer access the provider:

```sh
struo auth logout --provider tuist
```

Signing out of Struo also signs the Tuist CLI out of the same server, because
both use one session.

Without any credential, such as on a laptop nobody has signed in on or in a
pull request from a fork that receives no secrets, Struo warns once and uses
only the local cache: builds run and reuse local results, but nothing is
shared through Tuist. Remote execution still needs a credential and asks you
to sign in.

### Authenticate automation

Choose the authentication method supported by the environment.

#### Account token

Set `TUIST_TOKEN` to a Tuist account token authorized for the project's operations
when the runner can store a long-lived secret. The `ci` scope group covers the cache
and [live run reporting](#follow-runs-live). A token limited to
`project:cache:read` and `project:cache:write` can use the cache, but Tuist
refuses its live reports until it also has `project:runs:write`.

```sh
TUIST_TOKEN=tuist_... ./scripts/package-site.sh
```

#### OpenID Connect

Use [OpenID Connect](https://openid.net/developers/how-connect-works/) on a
supported automation runner. Where the runner offers an identity token, Struo
signs in on its own the way the Tuist CLI does, so cacheable commands need no
login step. Struo looks for an identity token on GitHub Actions with
`id-token: write`, on CircleCI and Bitrise with identity tokens enabled, and in
`TUIST_OIDC_TOKEN` on any other runner. Set `TUIST_OIDC_ACCOUNT` to choose the
Tuist account when the identity is connected to several. Struo keeps the
session where the Tuist CLI keeps it, so both tools share one sign-in, and it
exchanges the identity token again when the session expires.

To sign in as a separate step, log in without opening a browser:

```sh
struo auth login --provider tuist --no-browser
./scripts/package-site.sh
```

On GitHub Actions, grant identity-token permission before the login step:

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v6
  - run: struo auth login --provider tuist --no-browser
  - run: ./scripts/package-site.sh
```

The resulting session remains available for the rest of the job.

In an [Amp orb](https://ampcode.com/docs/orbs), Struo signs in with the orb's
identity token, so cacheable commands work without logging in first. Connect
the Amp workspace in your Tuist account's Integrations settings. When the
workspace is connected to several Tuist accounts, Struo authenticates as the
account in `TUIST_OIDC_ACCOUNT`, or else the manifest's `account`.

## Usage

### Verify a shared result

Use two machines with the same `struo.toml`, script, and input. On the first
machine, run the [example scripted workflow](/guide/scripted/):

```sh
./scripts/package-site.sh
```

The first run reports a cache miss. On a second machine whose local cache has
not seen this result, check out the same `site/` sources and run the script
again:

```sh
./scripts/package-site.sh
```

The second machine should report a cache hit and restore
`build/site.tar.gz`. Because its local cache has no matching entry, the hit
confirms that Tuist supplied the recorded result.

### Run actions on Tuist workers

When remote execution is enabled for the account, Tuist runs graph command
actions on single-use Linux workers. Struo uploads only the input files the
project cache does not already hold and reads outputs back from the same cache,
so results stay available to later builds and other machines.

Select the same Tuist infrastructure for caching and execution:

```toml
[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"

[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"
```

```sh
struo build --remote your_target
```

Struo follows the worker image the service currently runs, so image updates do
not require workspace changes. Each image partitions cached results, so the
first build after an image change runs its actions again. To fail instead of
following an image change, pin it with `execution_image = "sha-..."` in the
infrastructure.

Struo fails before uploading anything when the account has no execution
capacity, when the cache and execution name different projects, or when a
pinned `execution_image` differs from the image the service advertises.

### Run actions on macOS sandboxes

Builds that need an installed toolchain, such as Xcode, can run their actions on
single-use Tuist macOS sandboxes. Any machine can start the build, including a
Linux computer or CI runner, as long as the workspace commits
[toolchain facts](/reference/manifest#toolchain-instances) for the toolchain.

Add a `sandbox` table to the execution properties. It selects sandboxes instead
of Linux workers:

```toml
[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"

[infrastructure.execution.properties]
toolchain_roots = [{ "xcode-26" = { contents = "/Applications/Xcode_26.6.app/Contents" } }]

[infrastructure.execution.properties.sandbox]
xcode = "26.6"
lifetime_minutes = 30

[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"
```

```sh
struo build --remote MyFramework
```

| Field | Meaning |
| --- | --- |
| `sandbox.xcode` | Exact Xcode version the sandbox boots, from those Tuist serves. Defaults to the service's default. |
| `sandbox.os` | macOS release next to `xcode`, such as `macos-26`, when an Xcode is served on several. |
| `sandbox.memory_gb` | Sandbox memory: 8, 16 or 24. |
| `sandbox.lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 60. |

Produce the facts from any machine by measuring a sandbox:

```sh
struo edit refresh-toolchain-facts xcode-26 --executor tuist
```

The refresh boots one sandbox with the configured `sandbox` settings, finds
its Xcode installations, hashes the one `select` names and commits the facts.
It deletes the sandbox when it finishes. A toolchain family whose facts need a
tool's output declares producer actions, and each one runs like any other
action: on its own sandbox, under the guard, with the network denied, and
cached under the installation's evidence, so a later refresh of the same
installation boots no sandbox for it.

To check the facts against a second machine, run the refresh with `--verify`
on a Mac that has the same Xcode, or run `struo query check-toolchain-facts
xcode-26 --executor tuist` there. Both measure the sandbox and the Mac without
caches and succeed only when they produce the same record. All sandboxes of
one configuration boot the same image, so two of them cannot verify each
other.

`toolchain_roots` tells Struo where the sandboxes install each toolchain
instance, as described in the
[manifest reference](/reference/manifest#run-toolchain-actions-remotely).

For each action, Struo boots a sandbox, uploads the action's inputs, runs the
command under the toolchain guard, downloads the declared outputs and deletes
the sandbox. The guard checks the sandbox's toolchain against the committed
facts before the command runs. When they differ, the action fails with
`toolchain_unavailable` and the digest the sandbox has. Nothing reaches the
cache. A cache hit boots no sandbox.

When the service refuses to boot a sandbox with HTTP 429 or 503, or a sandbox
fails while it receives the inputs, Struo deletes it and boots a new one, up to
three sandboxes per action. Nothing has run at that point, so trying again
cannot duplicate work. A failure after the command starts is not retried.
These retries and resent requests share one budget per run of 32 retries and
10 minutes. After five infrastructure failures in a row, Struo stops placing
actions on the infrastructure's sandboxes and fails them with
`executor ... is unavailable`, so an outage ends the build quickly instead of
paying for each action. A refused boot does not count as a failure. After a
minute, one action tries a sandbox again; if it succeeds, Struo places actions
there again.

The client uploads the guard built for the sandboxes, Apple silicon macOS.
Struo releases ship it next to `struo` on every platform, so an installed Struo
needs no setup. A Struo built from source needs
`STRUO_WORKER_TOOLCHAIN_GUARD` set to an Apple silicon build of the guard.

### Follow runs live

Struo streams build and test runs to Tuist when the provider is configured and
the machine is authenticated. Struo prints a dashboard link as the run starts.
Open it to follow the graph, cache decisions, and captured output while the run
progresses.

Live reporting is best-effort: a missing endpoint or an expired session is
logged and never fails the run. Re-authenticate with `struo auth login
--provider tuist` when the session expires. A credential that can use the cache
but not create runs in the project, such as an account token without
`project:runs:write`, gets its reports refused.

### Publish application previews

Configure Tuist as the artifact publication provider in the repository root
`struo.toml`. If the project already defines this provider for caching, reuse
that definition and add only the artifact binding:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "application"

[infrastructure.artifacts]
name = "tuist"
```

```sh
struo auth login --provider tuist
struo artifact publish MyApplication --track review
```

Tuist receives the artifact and its dependencies and returns the project's
previews URL. Preview processing is asynchronous, so a publication receipt
does not mean an application is already available to install.

To publish after successful builds, add an explicit policy and authorize this
machine and workspace:

```toml
[infrastructure]
publish_on_build = ["MyApplication"]
```

```sh
struo artifact publish MyApplication --allow-on-build
struo build MyApplication
```

All requested builds must succeed, and the producer must approve the entire
artifact and its dependencies for automatic publication. Struo does not publish
without both the policy and local authorization. Changing the endpoint,
workspace or target requires new authorization; Struo rejects a changed project
destination before upload. See
[Artifacts](/guide/infrastructure/artifacts#publish-after-successful-builds)
for the provider-neutral policy and replay behavior.

#### Supported formats and retention

Tuist retains arbitrary artifact payloads without executing them. Metadata
documents are limited to one mebibyte and the full artifact with dependencies
to 20 GiB. Generic artifact contents remain private even in public projects.
Supported native previews use the project's default preview visibility:

- Ad-hoc signed macOS and simulator applications support automatic publication
  and previews. Physical-device applications do not.
- Debug-signed, non-instrumentation Android APKs support automatic publication.
  Unsigned APKs do not produce installable previews.

Other artifact formats remain available through authenticated downloads.
Publications expire after 30 days on hosted Tuist, or according to the
self-hosted app-preview retention setting. Repeating the same publication does
not reactivate an expired record. The returned URL does not guarantee permanent
file availability.

## Limits and cleanup

Struo respects the account's execution concurrency and waits when the worker queue is
full. An action can wait up to its timeout plus twenty minutes, including up to
fifteen minutes in Tuist's queue. Unsupported requirements, such as network
denial or a timeout longer than ten minutes, fail instead of running locally.

Workers run `linux/amd64`:

- Commands must resolve their tools inside the worker image, not on the
  computer that started the build. Struo does not wrap remote commands in the
  coordinator's mise installation.
- Workers look up a bare program name such as `sh` only through the action's
  `PATH`. When an action declares no `PATH`, Struo sends
  `/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`.
- Declared outputs must stay inside the execution workspace, but may sit
  outside the command's working directory. Stdout and stderr can be redirected
  to declared output files. Failed commands return the output files they
  produced, including redirected logs.
- The service may run an action more than once, for example after a restart,
  so place only actions that are safe to repeat on it.

macOS sandboxes run each action once, on a sandbox no other action uses:

- Sandboxes authenticate with the same Tuist session as the cache, so the cache
  must be the same Tuist infrastructure. The credential needs sandbox access on
  the account; macOS sandboxes are available by invitation.
- Each action boots its own sandbox, which costs a few seconds per cache miss.
  Struo deletes the sandbox when the action ends, including after a failure.
  When the delete fails, Struo logs a warning and keeps the action's result.
  `lifetime_minutes` bounds the cost of a sandbox that a failed delete or a
  crashed client leaves behind.
- Network denial applies the same macOS sandbox rules as a local action, so
  the command and everything it starts reach no network. Stdout and stderr can
  be redirected to declared output files.
- Non-default output symlink policies are not supported.

Struo validates returned paths and symbolic links before restoring outputs.
Links must not escape the workspace or expose undeclared coordinator files.

Keep `TUIST_CACHE_ENDPOINT` unset unless you need an override. If you set it,
choose an endpoint reachable by the coordinator that the workers also read from.

`TUIST_EXECUTION_ENDPOINT` likewise replaces the execution endpoint Tuist
advertises, for coordinators that reach the execution service from inside its
own network, such as Tuist runners. It changes only where Struo connects; the
credential and project stay the same.

### Cache failures

Struo retries transient cache failures up to three times. Interrupted uploads
restart rather than resume. Authentication, permission and quota refusals,
invalid requests, request timeouts and local file errors are not retried.

## Next steps

- [Remote Execution](/guide/infrastructure/remote-execution): declare the
  inputs and outputs remote actions need.
- [Artifacts](/guide/infrastructure/artifacts): publish build outputs with a
  provider-neutral policy.
- [Memory](/guide/memory/): inspect the status, cache state, and action identity
  Struo records for each run.
