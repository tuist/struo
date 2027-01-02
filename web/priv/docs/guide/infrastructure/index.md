# Remote cache

CI has probably just built the code you checked out. With a remote cache, also called a shared cache, your computer downloads that result instead of building it again.

The cache lives at an infrastructure provider, a service you choose or run yourself. Some providers can do more than store results. You don't need one to use Struo on a single computer, and a shared cache is usually the first thing worth adding.

| You want to | Use |
| --- | --- |
| Reuse what CI or a teammate already built | A [shared cache](#share-results-across-machines) |
| Run work on more or different computers | [Remote execution](#run-actions-on-another-machine) |
| Give people a build to download or install | [Artifacts](/guide/infrastructure/artifacts) |

## Share results across machines

Describe the provider in your `struo.star`, then select it:

```starlark
infrastructure(
    name = "team_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "team_cache"})
```

`infrastructure` describes one provider, under a name you choose.
`use_infrastructure` says which one holds the shared cache. Every provider is
set up this way; only the settings differ.

`token_env` names an environment variable, so the token itself never goes in the
file. You can commit it safely.

Struo still keeps its local cache and checks it first. It asks the shared cache
only for results your computer doesn't have.

Computers reuse each other's command results only when they have the same operating system
and architecture. If your team works on Macs and CI runs on Linux, let a CI job on macOS
fill the cache for them.

### Use one provider for all your projects

You can also describe a provider for yourself, in `~/.config/struo/config.toml`. This
file uses TOML, with the same fields:

```toml
[infrastructures.team_cache]
kind = "http_cache"
url = "https://cache.example.com"
auth = { kind = "bearer", token_env = "BUILD_CACHE_TOKEN" }

[infrastructure.cache]
provider = "team_cache"
```

A project's `struo.star` takes precedence.

[CI](/guide/ci) shows a full setup, including pull requests from
people you don't trust.

## Run actions on another machine

Some providers also run work. Select one the same way:

```starlark
use_infrastructure(execution = {"provider": "team_builders"})
```

Then add `--remote` to the commands that should use it:

```sh
struo build --remote app
```

Struo sends the files the work needs, runs it there, and brings the outputs back.
[Remote execution](/guide/infrastructure/remote-execution) has an example from
start to finish.

## Available providers

| Provider | Remote cache | Remote execution | Choose it when |
| --- | --- | --- | --- |
| [Tuist](/guide/infrastructure/tuist) | Yes | Yes, when enabled for your account | You want a hosted service with nothing to run yourself. |
| [Object storage](/guide/infrastructure/object-storage) | Yes | No | You have an S3 or Azure bucket, or a shared directory. |
| [HTTP cache](/guide/infrastructure/http-cache) | Yes | No | You want to run a small cache server. Struo includes one. |
| [Bazel Remote APIs](/guide/infrastructure/reapi) | Yes | If the service offers it | You already run a cache or workers made for Bazel. |

The cache and the workers can come from different providers. The exception is workers
that use the Bazel Remote APIs: they read their input files from the cache on their own
server, so select that server for both.

Some features need more than a cache: [live runs](/guide/infrastructure/tuist#follow-runs-live), which let you follow a build or
test while it happens, [publishing artifacts](/guide/infrastructure/artifacts) to other people, [selecting tests by coverage](/guide/graph/test-selection#coverage-assisted-selection),
and [handing out tests](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts) to
CI jobs. They need a provider that supports them, so check its page first.

## Run locally for one invocation

To ignore the shared cache for one command:

```sh
STRUO_CACHE_PROVIDER=local struo build app
```

For remote execution, leave out `--remote`.

## Read next

- [CI](/guide/ci#give-ci-access): decide which jobs may write to the shared cache.
- [Remote execution](/guide/infrastructure/remote-execution): run work on other
  computers.
- [Building a provider](/reference/infrastructure/providers): connect a service you
  operate to Struo.
