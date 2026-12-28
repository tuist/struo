# Why Struo

Your automation is written in too many languages, and too much of it belongs to
the service that runs it. Struo gives you one language and one graph, which can
integrate the graphs you already have, and lets you choose the infrastructure.

## One project, many graphs

Every project is a graph of things that depend on each other. Today that graph is
split into pieces that can't see one another:

| Graph | Where it's written |
| --- | --- |
| CI jobs | `.github/workflows`, `.gitlab-ci.yml` |
| Builds and tests | An Xcode project, `CMakeLists.txt`, `turbo.json` |
| Project dependencies | `Cargo.toml`, `go.mod`, `package.json` |
| System dependencies | `Brewfile`, `mise.toml`, a setup script |

None of these files describes the whole project, so it's hard to optimize. People
connect the pieces by hand, and anything built on top has to learn every format first.

**Struo is one [graph](/guide/graph/) that can integrate the ones you have.** It reads
the projects it understands, and you declare the rest beside them. People, CI, and
[coding agents](/guide/harness) then ask one graph the same questions, such as which
tests a change affects, and reuse the same results.

## Your automation belongs to your provider

Every CI service has its own workflow language, so leaving one means rewriting your
automation for the next. Caching and observability are then added on top, each with
its own setup. The longer you stay, the more it costs to leave.

**Struo separates the work from where it runs.** You describe the work once, and
name your [infrastructure provider](/guide/infrastructure/) in one place. To change
providers, you change that declaration. Your automation stays the same.

## Build systems ask you to start over

Build systems such as Bazel proved what a single graph can do. But they don't build
on the graphs you have. They need your project described again in their own files,
which you write or generate, and then keep up to date.

**Struo starts from what's already there.** It reads
[the projects it understands](/guide/graph/ecosystems), such as a Cargo workspace or
an Xcode project, and your existing tools keep working. You write Struo's
[language](/guide/language) only for what those files don't say, and you can start
with [a single script](/guide/scripted/).

## When you don't need Struo

If one tool covers your whole project and everything runs in seconds, keep it. The
same goes for a Bazel graph that your team already trusts.

## Next steps

- [Getting Started](/guide/getting-started): pick what you want to do, and try it.
- [Key Concepts](/guide/concepts): the seven words the guide uses, with one
  example.
- [Bazel Alternatives](/guide/bazel-alternatives): compare Struo with other build
  systems.
