# Bazel Alternatives, Compared: Where Struo Fits (2026)

Struo is an open-source, MIT-licensed Bazel alternative with remote caching and
remote execution. Unlike Bazel, it can derive build targets from the project
definitions and scripts you already have instead of requiring `BUILD` files.
When you want to define the graph yourself, declare targets in `struo.toml` or
in Starlark [`struo.star` build files](/guide/graph/starlark), and write your own
target kinds in Starlark. [Bazel Parity](/guide/graph/bazel-parity) compares a
Starlark-only Struo build with Bazel on one workspace.

This page explains where Struo fits, then lists other build systems teams
evaluate in Bazel's place, A to Z, with what each one's own documentation says.
It is written by the Struo team and is not a ranking.

## How to read this list

[Bazel](https://bazel.build/start/bazel-intro) describes targets in `BUILD`
files and can [distribute build and test actions](https://bazel.build/remote/rbe)
across machines through the open Remote Execution API, which also provides
remote caching. It is the reference point here, not a row in the table.

Alternatives differ in two ways that matter most when leaving or avoiding
Bazel:

- **How you describe the build.** Some tools ask for their own target files,
  like Bazel. Others read package manifests, task configuration, or existing
  project files.
- **What runs remotely.** A remote cache reuses results that some machine
  already produced. Remote execution sends work that still needs to run to
  other machines. Some tools document both, some only a cache.

Cells summarize each option's own documentation, linked in the table. They do
not describe speed, price, or maturity.

## Where Struo fits

Struo starts from what a repository already contains:

- **Existing projects.** Struo can discover supported Cargo, Swift Package
  Manager, Xcode, Mix, CMake, Nx, and Turborepo projects, among others, and
  build them without a parallel set of target declarations. See the
  [ecosystem guides](/guide/graph/ecosystems).
- **Existing scripts.** Header comments declare a script's inputs and outputs,
  and Struo caches it as an action. See
  [scripted automation](/guide/scripted/).
- **Typed targets.** When no native adapter covers the work, targets can be
  declared in `struo.toml`. See the [Build Graph guide](/guide/graph/).

Caching and execution are configured separately in the repository's
`struo.toml`. A [shared cache](/guide/infrastructure/#share-results-across-machines)
can be an HTTP server, your own object storage bucket, or Tuist, and
[remote execution](/guide/infrastructure/remote-execution) runs declared
actions on single-use Tuist workers. The
[provider list](/guide/infrastructure/#available-providers) shows which provider
supports which capability.

Support differs by ecosystem, and several paths are experimental, including
[Bazel workspaces](/guide/graph/bazel), the
[Swift package importer](/guide/graph/swift-packages),
[Go](/guide/graph/go), and [Zig](/guide/graph/zig) graph discovery. Native
adapters cover documented subsets, not every native feature: for example, the
[Cargo path](/guide/graph/rust#limitations) reads only the `dev` and `test`
profiles, so it does not provide release-profile parity. Check the guide for
your ecosystem before replacing a working build.

## Options at a glance

| Option | Build files | Remote cache, execution |
| --- | --- | --- |
| [Buck2](https://buck2.build/docs/about/why/) | `BUCK`, Starlark rules | Both, REAPI |
| [Gradle](https://docs.gradle.org/current/userguide/build_cache.html) | Build scripts | Cache, HTTP |
| [moon](https://moonrepo.dev/docs/concepts/task) | `moon.yml` | Cache, REAPI or Depot |
| [Nx](https://nx.dev/docs/concepts/types-of-configuration) | `nx.json`, `project.json` | Both, Nx Cloud |
| [Pants](https://www.pantsbuild.org/stable/docs/using-pants/key-concepts/targets-and-build-files) | `BUILD`, inferred deps | Both, REAPI |
| [Please](https://please.build/basics.html) | `BUILD`, plugin rules | Both, REAPI; HTTP cache |
| [Struo](/guide/getting-started) | Native or Starlark | Both; cache via HTTP, S3, Tuist |
| [Turborepo](https://turborepo.com/docs/reference/configuration) | `turbo.json` | Cache, Vercel or self-hosted |

REAPI is Bazel's Remote Execution API. "Cache" means the project's remote
caching guide describes a shared cache but no remote execution; "Both" means
it documents both. Nx Cloud distributes CI tasks across its agents, and the
Nx cache can also be self-hosted. Struo runs remote work in provider sandboxes. Remote caching
and execution docs: [Buck2](https://buck2.build/docs/users/remote_execution/),
[Gradle](https://docs.gradle.org/current/userguide/build_cache.html),
[moon](https://moonrepo.dev/docs/guides/remote-cache),
[Nx cache](https://nx.dev/docs/features/ci-features/remote-cache) and
[distribution](https://nx.dev/docs/features/ci-features/distribute-task-execution),
[Pants](https://www.pantsbuild.org/stable/docs/using-pants/remote-caching-and-execution),
[Please](https://please.build/remote_builds.html),
[Struo](/guide/infrastructure/#available-providers), and
[Turborepo](https://turborepo.com/docs/core-concepts/remote-caching).

Struo can also read [Nx](/guide/graph/nx) and
[Turborepo](/guide/graph/turborepo) workspaces, keeping them as the source of
truth for projects and tasks while Struo schedules and caches the work.

## When to keep Bazel

Keep Bazel when you already have a reliable graph and remote execution. A
cache profile or a rule improvement can cost less than a migration. Bazel's
established language-rule ecosystem can also be a better fit when Struo lacks
an integration you need.

Struo's [Bazel adapter](/guide/graph/bazel) is experimental and is not a
drop-in Bazel build: it supports `MODULE.bazel` workspaces only, needs a
pinned analysis bridge, and does not run tests or binaries through the graph.
Struo is also not a substitute for a native feature its adapter does not
support. Keep that part of the native workflow, model a supported boundary
explicitly, or choose another build system.

The [comparison with Bazel and Buck2](/guide/getting-started#compare-struo-with-bazel-and-buck2)
goes into more detail on each difference.

## First experiment

Pick one artifact your team rebuilds often. [Cache one script](/guide/getting-started#run-a-cacheable-script)
or build a supported project with `struo build`, and confirm that a repeat run
is a cache hit and that a deleted output is restored. Then configure a
[shared cache](/guide/infrastructure/) and run the same commit on a second
machine. To compare with Bazel or another tool, use the same project and
toolchains with a cold cache, an unchanged repeat, and a source edit, and
include configuration maintenance in the comparison.

## Frequently asked questions

### Is Struo a Bazel alternative?

Yes. Like Bazel, Struo caches actions by their declared inputs and can run
them remotely. Unlike Bazel, it can derive targets from supported project
definitions and scripts, so it does not require `BUILD` files. Teams that
want an explicit graph can declare targets in `struo.toml` and define their
own target kinds in Starlark.

### Can Struo build an existing Bazel workspace?

Only experimentally. The [Bazel adapter](/guide/graph/bazel) builds supported
action closures from `MODULE.bazel` workspaces. WORKSPACE-only projects and
graph-owned test and run execution are unsupported.

### Is Struo faster than Bazel?

This page makes no performance claim. No controlled comparison between Struo
and Bazel or any other option above is published here. Measure on your own
project.

### Does Struo replace Nx or Turborepo?

Not necessarily. Struo can read an existing Nx or Turborepo workspace and cache
and run its tasks, while those tools stay the source of truth for projects and
task dependencies.

## Sources and review

Sources checked on **2026-12-04**. Written by the Struo team from each
option's own documentation, linked in the table; it is not an independent
benchmark, and no price, performance, or maturity ranking is implied. Options
are listed alphabetically. Confirm current support and licensing with each
project before adopting it.
