# Tuist

[Tuist](https://tuist.dev/?utm_source=struo.run&utm_medium=referral&utm_campaign=cross-site&utm_content=docs-tuist-provider)
is a hosted service for development teams. Struo can use it to store shared
results, so one computer reuses what another finished, and to run
[actions](/guide/concepts#action) on Tuist's Linux and macOS machines.

Everything on this page needs a Tuist account and a project in it. Building,
testing, and the local cache on your computer work without one.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | [Linux AMD64 workers](#run-actions-on-tuist-workers), when enabled for the account; [macOS sandboxes](#run-actions-on-macos-sandboxes), by invitation |
| Artifact publication | Yes, with [application previews](#publish-application-previews) |
| Live run reporting | [Yes](#follow-runs-live) |
| Test selection and sharding | Yes, for [selecting](/guide/graph/test-selection#coverage-assisted-selection) and [splitting](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts) tests |
| Project setup | [`struo connect`](#create-and-connect-a-project) |
| Authentication | [`struo auth login` or `TUIST_TOKEN`](#authentication) |

You turn on each capability separately. The shared cache is the usual first step.

## Prerequisites

- A Tuist account. `struo connect` opens the sign-in for you and can create the
  project.
- For remote execution, read and write access to the project that holds your
  shared cache, and remote execution enabled for the account.

## Configuration

### Create and connect a project

Run this in your repository:

```sh
struo connect --provider tuist --create
```

The command signs you in when needed, creates a project named after your
workspace directory under your personal account, and adds the project to the
`struo.toml` at the root of the repository. Commit the file so teammates and CI
use the same project. It holds no credentials: each computer still
[signs in](#authentication) before it can use the shared cache.

To choose the name, or to create the project in an organization, pass both
explicitly:

```sh
struo connect --provider tuist --create --account acme --project app
```

Leave out `--create` to connect a project that already exists. Without an
account and project, Struo lists the projects you can access and connects
automatically when there is exactly one:

```sh
struo connect --provider tuist --account acme --project app
```

You can run the command again safely. Add `--dry-run` to see the result without
signing in or changing anything; together with `--create` it needs `--account`.
See the [`struo connect` reference](/reference/cli/connect) for every option.

### Configure the cache

`struo connect` writes these tables. You can also add them to the root
`struo.toml` yourself:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"

[infrastructure.cache]
provider = "tuist"
```

Replace `acme` and `app` with your Tuist account and project.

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

Use two computers with the same `struo.toml`, script, and input. On the first
one, run the [example script](/guide/scripted/):

```sh
./scripts/package-site.sh
```

The first run reports a cache miss. On a second computer that has never run the
script, check out the same `site/` files and run it again:

```sh
./scripts/package-site.sh
```

The second computer reports a cache hit and restores `build/site.tar.gz`. Its
local cache was empty, so the result came from Tuist. If it reports a miss
instead, compare `PATH` on both computers, because a script's result
[depends on it](/guide/scripted/caching#share-results-between-computers).

Set `STRUO_CACHE_READ_ONLY=1` for jobs that should read shared results without
publishing their own, such as pull requests.

### Run actions on Tuist workers

Tuist can run build and test actions on Linux workers, each used for one action.
[Latency](/guide/infrastructure/remote-execution#latency) explains how the
distance to the workers affects a build. Use the same Tuist project for the cache
and for execution:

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

```sh
struo build --remote your_target
```

Struo uploads the input files the project doesn't have yet, runs the action on
a worker, and downloads the outputs. Later builds and other computers reuse the
result.

The command fails before uploading anything when remote execution isn't enabled
for the account, or when the cache and execution name different projects.

Prepare your actions for the worker:

- Workers run `linux/amd64`, and an action uses the tools in the worker's image,
  not the ones on your computer. An action that sets no `PATH` gets
  `/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`.
- Outputs must stay inside the workspace. When a command fails, Struo still
  downloads the outputs it wrote, such as logs.
- Tuist can run an action more than once, for example after a restart. Run only
  actions that are safe to repeat.
- An action that denies network access or has a timeout longer than ten minutes
  fails. Run it without `--remote`.

When all workers are busy, actions wait in a queue for up to fifteen minutes.

Struo uses the worker image Tuist currently runs. After Tuist updates it, the
first build runs its actions again. To make builds fail instead of following an
update, set `execution_image = "sha-..."` in `[infrastructures.tuist]`.

### Run actions on macOS sandboxes

Actions that need Xcode can run on Tuist's macOS sandboxes, even when you start
the build on Linux. macOS sandboxes are available by invitation, and your
account needs sandbox access.

Add a `sandbox` table to the execution settings. It selects sandboxes instead of
Linux workers:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"

[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"

[infrastructure.execution.properties]
toolchain_roots = [{ "xcode-26" = { contents = "/Applications/Xcode_26.6.app/Contents" } }]

[infrastructure.execution.properties.sandbox]
xcode = "26.6"
lifetime_minutes = 30
```

| Field | Meaning |
| --- | --- |
| `sandbox.xcode` | Exact Xcode version, from those Tuist offers. Defaults to Tuist's default. |
| `sandbox.os` | macOS release, such as `macos-26`, when Tuist offers that Xcode on several. |
| `sandbox.memory_gb` | Sandbox memory: 8, 16 or 24. |
| `sandbox.lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 60. |

`toolchain_roots` says where Xcode is installed in the sandbox. The name
`xcode-26` refers to a
[toolchain you declare in `struo.toml`](/reference/manifest#toolchain-instances).
A toolchain has a facts file, which describes one exact Xcode so that a computer
without it can prepare the build. Create the file by measuring a sandbox, then
commit it:

```sh
struo edit refresh-toolchain-facts xcode-26 --executor tuist
```

Now build from any computer:

```sh
struo build --remote MyFramework
```

Each action that isn't cached starts its own sandbox, which adds a few seconds.
Struo deletes the sandbox when the action ends. A cache hit starts none.

Before running a command, Struo checks the sandbox's Xcode against the facts
file. When they differ, the action fails with `toolchain_unavailable` and nothing
is saved. Refresh the facts to fix it. To check the facts on a second machine,
run this on a Mac with the same Xcode:

```sh
struo query check-toolchain-facts xcode-26 --executor tuist
```

If a sandbox doesn't start, Struo tries again with a new one. It never retries
after your command has started. When sandboxes keep failing, the build stops with
`executor ... is unavailable`; run it again later.

An action that denies network access works on a sandbox. An action that changes
how symbolic links in outputs are stored does not; run it locally. If you built
Struo from source, set `STRUO_WORKER_TOOLCHAIN_GUARD` to an Apple silicon build of
its toolchain guard. Released versions include it.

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

### Select and split tests

Once your project is connected, Struo can keep test coverage in Tuist to
[run only affected tests](/guide/graph/test-selection#coverage-assisted-selection),
and let Tuist hand out the parts when you
[split tests across CI jobs](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts).

### Publish application previews

Tuist can receive the [artifacts](/guide/infrastructure/artifacts) you publish and
turn supported applications into previews that people install from a link. Add
the artifact table next to your existing `[infrastructures.tuist]`:

```toml
[infrastructure.artifacts]
provider = "tuist"
```

```sh
struo auth login --provider tuist
struo artifact publish MyApplication --track review
```

Struo uploads the artifact and prints the project's previews URL. Tuist then
prepares the preview, so the application can take a moment to appear.

| Application | Preview | Can publish after a build |
| --- | --- | --- |
| macOS and simulator applications with ad-hoc signing | Yes | Yes |
| Applications for physical Apple devices | No | No |
| Android APKs signed with the debug key, other than instrumentation tests | Yes | Yes |
| Unsigned Android APKs | No | No |

Tuist stores every other artifact too, as an authenticated download. These
downloads stay private even in a public project, while previews follow the
project's preview visibility. One artifact and its dependencies can be up to
20 GiB.

To publish each time a build succeeds, list the target, then allow it once on
this computer:

```toml
[infrastructure]
publish_on_build = ["MyApplication"]
```

```sh
struo artifact publish MyApplication --allow-on-build
struo build MyApplication
```

See [Publish after successful builds](/guide/infrastructure/artifacts#publish-after-successful-builds)
for when you need to allow it again.

### Override the endpoints

Most setups should leave these variables unset. Use them when a machine must
reach Tuist through another address, such as a Tuist runner inside Tuist's
network:

- `TUIST_CACHE_ENDPOINT` replaces the shared cache address. Remote workers must
  read from the same cache.
- `TUIST_EXECUTION_ENDPOINT` replaces the remote execution address.

Your credentials and project stay the same.

## Cleanup

Published artifacts expire after 30 days on hosted Tuist, or after the
app-preview retention period on a self-hosted server. Publishing the same artifact
again does not bring an expired one back, so keep your own copy of anything you
need longer.

Struo deletes macOS sandboxes for you. If a computer crashes before it can,
`lifetime_minutes` limits how long the sandbox keeps running.

To stop using Tuist, remove its tables from `struo.toml` and
[sign out](#authentication). Results in your local cache stay usable.

## Next steps

- [Use Struo in CI](/guide/ci): share the cache between CI and your team.
- [Test Selection](/guide/graph/test-selection): select tests by the code
  they ran before.
- [Remote Execution](/guide/infrastructure/remote-execution): declare the
  inputs and outputs remote actions need.
- [Artifacts](/guide/infrastructure/artifacts): package and publish what
  you build.
