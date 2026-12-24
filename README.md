<p align="center">
  <img src="assets/logo.png" width="120" alt="Struo logo" />
</p>

<h1 align="center">Struo</h1>

<p align="center">
  <strong>A multi-language build system for your existing projects.</strong><br />
  Shared caching, affected test selection, and optional remote execution for developers, coding agents, and CI.
</p>

<p align="center">
  <a href="https://github.com/tuist/struo/actions/workflows/struo.yml"><img src="https://github.com/tuist/struo/actions/workflows/struo.yml/badge.svg" alt="CI status" /></a>
  <a href="https://github.com/tuist/struo/releases"><img src="https://img.shields.io/github/v/release/tuist/struo?label=release" alt="Latest release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license" /></a>
</p>

<p align="center">
  <a href="https://struo.run/docs"><b>Documentation</b></a> ·
  <a href="https://struo.run/docs/guide/getting-started"><b>Getting started</b></a> ·
  <a href="https://struo.run/blog"><b>Blog</b></a> ·
  <a href="https://struo.run/changelog"><b>Changelog</b></a>
</p>

---

*Struo* is Latin for "I build". Bring caching and remote execution to your
builds, wherever you start:

| Start from | What Struo does |
| --- | --- |
| **Your scripts** | Declares cacheable work with `# struo` headers. Remote execution needs an eligible command and a compatible provider environment. |
| **Your projects** | Derives targets from supported native definitions, including Cargo, Swift Package Manager, Xcode, and Mix. Each adapter has documented limits; some are experimental. |
| **Your build graph** | Declares typed targets in Struo's own language and composes them into one queryable graph. |

Start with one script or a supported native project before modeling more work.
Check the [ecosystem guides](https://struo.run/docs/guide/graph/ecosystems) for
toolchain requirements, dependency-resolution behavior, and unsupported features.
For adoption tradeoffs, [compare Struo with Bazel and Buck2](https://struo.run/docs/guide/bazel-alternatives#compare-struo-with-bazel-and-buck2).

## Quick start

Install Struo with [mise](https://mise.jdx.dev/):

```sh
mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"
```

Point it at a supported native project:

```sh
cd path/to/project
struo query targets
struo build
```

Run `struo test` when the discovered graph supports tests. The experimental
Bazel adapter requires additional analysis tools and does not support
graph-owned test execution. Keep your native workflow for unsupported features.

Or make a script cacheable by declaring what it reads and writes:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "message.txt"
# struo output "build/greeting.txt"
mkdir -p build
cp message.txt build/greeting.txt
```

The first run records the result; the next one restores `build/greeting.txt`
from the cache until `message.txt` changes.

## Built for agents

Every capability is reachable without reading prose docs. Agents discover
target kinds, pull runnable starters, validate drafts, and commit edits through
the `struo mcp` server, and every MCP tool has a matching `struo query` or
`struo edit` command so humans can reproduce what an agent did.

## Learn more

- [Documentation](https://struo.run/docs): guides for every ecosystem and the full reference.
- [SDKs](https://struo.run/docs/guide/sdk/): cache work and build graphs from Rust, Elixir, Swift, Ruby, JavaScript, and C.
- [RFCs](rfcs/): design documents for the build graph and runtime.

Struo was previously called Once.

## License

Struo is released under the [MIT license](LICENSE).
