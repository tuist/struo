# Infrastructure for Shared Cache and Remote Execution

Struo caches and runs actions locally with no setup. Add infrastructure to share
cached results across machines, run actions remotely, or publish build artifacts.

Each capability is configured independently in the repository root
`struo.toml`. A repository can store results in one provider, run actions in
another, or use only one of them.

Each provider guide starts with a Capabilities table listing what the provider
supports, how you set it up, and how it authenticates.

## Share results across machines

A cache provider lets another developer, CI runner, or coding agent reuse an
action result instead of running it again. Name the provider and select it in
the root `struo.toml`:

```toml
[infrastructures.build_cache]
kind = "http_cache"
url = "https://cache.example.com"
auth = { kind = "bearer", token_env = "BUILD_CACHE_TOKEN" }

[infrastructure.cache]
provider = "build_cache"
```

Pick a provider that offers a shared cache from the
[provider list](#available-providers): a
[bucket](/guide/infrastructure/object-storage) or an
[HTTP build cache](/guide/infrastructure/http-cache) you already run, or a
hosted service such as [Tuist](/guide/infrastructure/tuist) or any
[Bazel remote cache](/guide/infrastructure/reapi).

## Run actions on another machine

[Tuist](/guide/infrastructure/tuist) runs actions on single-use Linux workers
and macOS sandboxes, and any
[Bazel Remote Execution API](/guide/infrastructure/reapi) service runs them on
its own fleet. Select one for execution in the root `struo.toml`:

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

Then build through it:

```sh
struo build --remote your_target
```

Struo sends only the declared inputs, runs the command on a fresh worker, and
retrieves the declared outputs. Read
[Remote Execution](/guide/infrastructure/remote-execution) for scripts, build
graphs, and limits.

## Available providers

Each guide covers prerequisites, configuration, usage, and limits.

| Provider | Shared cache | Remote execution | Environment |
| --- | --- | --- | --- |
| [Tuist](/guide/infrastructure/tuist) | Yes | When enabled for your account | Single-use Linux workers and macOS sandboxes; also artifacts and live reporting |
| [HTTP cache](/guide/infrastructure/http-cache) | Yes | No | Any server with `GET`, `HEAD`, and `PUT` |
| [Object storage](/guide/infrastructure/object-storage) | Yes | No | Your S3 or Azure bucket, or a shared directory |

Services built for Bazel, such as bazel-remote, NativeLink, Kura, BuildBuddy, or
EngFlow, also work through the
[Bazel Remote APIs](/guide/infrastructure/reapi) they implement: any of them can
hold the shared cache, and those that support remote execution can run actions.

[Buildkite](/guide/infrastructure/buildkite) is not a cache or execution
provider. It is an example of CI orchestration for
[triggers](/guide/infrastructure/triggers).

## Publish artifacts

[Artifacts](/guide/infrastructure/artifacts) are a third, independent
capability: Struo packages immutable build products and publishes them to the
configured infrastructure, which decides how people download, install, or
serve them.

## Run locally for one invocation

The local cache stays available after you configure a shared cache. Set
`STRUO_CACHE_PROVIDER=local` to skip the shared cache for one command:

```sh
STRUO_CACHE_PROVIDER=local ./scripts/package-site.sh
```

For execution, omit `--remote` to run on the current computer.

## Next steps

- [Available providers](#available-providers), to choose a shared cache and
  follow its guide.
- [Remote Execution](/guide/infrastructure/remote-execution), to run scripts and
  graph actions in fresh environments.
- [Become an Infrastructure Provider](/guide/infrastructure/providers), if you
  operate a cache service and want to integrate it with Struo.
