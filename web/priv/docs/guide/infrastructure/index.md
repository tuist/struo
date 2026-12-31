# Remote Cache and Remote Execution

If CI built the code you just checked out, download the result from a [remote cache](#share-results-across-machines) instead of building it again. Both machines need matching inputs, operating systems and architectures.

You can also [run work on another machine](#run-actions-on-another-machine)
or [publish files for others to download](/guide/infrastructure/artifacts).
[Compare providers](#available-providers) to see which services you need.

::: cards
- checkup_list [Plan shared infrastructure](/reference/infrastructure/providers): Choose a cache, workers, or publication without creating resources.

  Read https://struo.run/docs-markdown/guide/infrastructure for the exact steps. Inspect this project's build setup and recommend whether to start with shared caching, remote execution, or artifact publication. Draft only the necessary local configuration using placeholder endpoints and credential variable names. Keep changes local and reversible; use no real secrets, remote writes, provisioning, sign-ins, or connection commands. Verify that each selected capability exists in the documented contract and that the example configuration selects the intended named infrastructure. Report platform compatibility limits and a concrete future verification procedure, without claiming an unrun remote check passed.
:::

<!-- reference -->

Struo works on one computer without any setup. Most teams start with a shared cache and stop there until builds get slow for another reason.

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

[Use Struo in CI](/guide/ci) shows a full setup, including pull requests from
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
[Remote Execution](/guide/infrastructure/remote-execution) has an example from
start to finish.

## Available providers

| Provider | Shared cache | Remote execution | Choose it when |
| --- | --- | --- | --- |
| [Tuist](/guide/infrastructure/tuist) | Yes | Yes, when enabled for your account | You want a hosted service with nothing to run yourself. |
| [Object storage](/guide/infrastructure/object-storage) | Yes | No | You have an S3 or Azure bucket, or a shared directory. |
| [HTTP cache](/guide/infrastructure/http-cache) | Yes | No | You want to run a small cache server. Struo includes one. |
| [Bazel Remote APIs](/guide/infrastructure/reapi) | Yes | If the service offers it | You already run a cache or workers made for Bazel. |

The cache and the workers can come from different providers.

Some features need more than a cache: observability, which lets you follow a build or
test while it runs, [publishing](/guide/infrastructure/artifacts) to other people, [selecting tests by coverage](/guide/graph/test-selection#coverage-assisted-selection),
and [handing out tests](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts) to
CI jobs. The hosted service in the table is the only listed provider that supports these capabilities today.

## Run locally for one invocation

To ignore the shared cache for one command:

```sh
STRUO_CACHE_PROVIDER=local struo build app
```

For remote execution, leave out `--remote`.

## Next steps

- [Use Struo in CI](/guide/ci): set up a shared cache from start to finish.
- [Remote Execution](/guide/infrastructure/remote-execution): run work on other
  computers.
- [Secrets](/guide/security/secrets): give your work passwords and tokens safely.
- [Become a provider](/reference/infrastructure/providers): connect a service you
  operate to Struo.
