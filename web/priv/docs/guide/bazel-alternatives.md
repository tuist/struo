# Bazel Alternatives, Compared: Where Struo Fits (2026)

Before you rewrite a build to replace Bazel, compare one output you depend on. With Struo, you can cache an existing script or build a supported project from its own project files. Check that you get the same output, then see what runs again after a source edit.

Struo is an open-source, MIT-licensed option with remote caching and remote execution. This comparison comes from the Struo team, not an independent benchmark. Keep a reliable Bazel graph if a migration would add maintenance or lose support you need.

::: cards
- checkup_list [Compare one build artifact](/reference/checks): Gather local evidence before choosing a replacement build system.

  Read https://struo.run/docs-markdown/guide/bazel-alternatives for the exact steps and linked references. Help me choose one artifact to compare with our current build. Check project support first, and keep the existing build definitions and toolchain versions unchanged. Use an isolated local copy for the experiment.

  Inspect commands and dependencies for side effects before running them. Record a cold run with an isolated cache, an unchanged repeat, and a reversible source edit. Check output contents and verify restoration after deleting only the experiment's generated output. Report commands, timings, cache results, compatibility gaps, and configuration effort without generalizing speed from this sample. Keep changes local; do not clear shared caches, configure remote services, commit, push, or deploy. Stop if you cannot isolate the experiment safely.
:::

<!-- reference -->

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

- **Existing projects.** Struo reads Cargo, Go, Swift Package Manager, Xcode, Mix,
  CMake, Nx, Turborepo, and other projects, and builds them without a second set
  of build files. See [Find Your Project Type](/guide/graph/ecosystems).
- **Existing scripts.** Comment lines declare a script's inputs and outputs, and
  Struo reuses its result. See [Scripts](/guide/scripted/).
- **Declared targets.** You can describe the rest in Starlark. See
  [Graph](/guide/graph/). Declare targets in one
  [`struo.star`](/guide/graph/starlark), and write your own target kinds in Starlark.

A [shared cache](/guide/infrastructure/#share-results-across-machines) can be an
HTTP server, your own storage bucket, or a hosted service.
[Remote execution](/guide/infrastructure/remote-execution) runs work on other
computers.

Struo covers the common features of each project type, not all of them, and
support for some is experimental. For example, it doesn't build every
[Cargo profile](/guide/graph/rust). Read the reference for your project before you
replace a working build.

## Options at a glance

| Option | Build files | Remote cache, execution |
| --- | --- | --- |
| [Buck2](https://buck2.build/docs/about/why/) | `BUCK`, Starlark rules | Both, REAPI |
| [Gradle](https://docs.gradle.org/current/userguide/build_cache.html) | Build scripts | Cache, HTTP |
| [moon](https://moonrepo.dev/docs/concepts/task) | `moon.yml` | Cache, REAPI or hosted service |
| [Nx](https://nx.dev/docs/concepts/types-of-configuration) | `nx.json`, `project.json` | Both, hosted task distribution |
| [Pants](https://www.pantsbuild.org/stable/docs/using-pants/key-concepts/targets-and-build-files) | `BUILD`, inferred deps | Both, REAPI |
| [Please](https://please.build/basics.html) | `BUILD`, plugin rules | Both, REAPI; HTTP cache |
| [Struo](/guide/getting-started) | Native or Starlark | Both; cache via HTTP, S3, or hosted service |
| [Turborepo](https://turborepo.com/docs/reference/configuration) | `turbo.json` | Cache, hosted or self-hosted |

REAPI is Bazel's Remote Execution API. "Cache" means the project's remote
caching documentation describes a shared cache but no remote execution; "Both" means
it documents both. Nx's hosted service distributes CI tasks across its agents, and the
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

## Compare Struo with Bazel and Buck2

For a Rust workspace, see the build times and setup costs in
[Struo vs Bazel](https://struo.run/compare/bazel) and
[Struo vs Buck2](https://struo.run/compare/buck2).

[Bazel](https://bazel.build/start/bazel-intro) describes targets in `BUILD`
files. [Buck2](https://buck2.build/docs/about/why/) uses `BUCK` files. Both build
many languages, share results, and run work remotely, as Struo does. You can also
adopt each of them one part at a time. These are the differences:

| | Struo | Bazel and Buck2 |
| --- | --- | --- |
| Your project files | Reads supported ones directly | You write or generate build files |
| Existing scripts | Comment lines in the script | A rule that runs the script |
| Custom steps | Targets and your own kinds in Starlark | Rules in Starlark |
| Language support | Common features of each project type, some experimental | Depends on the rules you choose; Bazel's are the most established |

Choose Struo when you want to reuse work from the projects and scripts you have,
without maintaining a second description of them.

## When to keep Bazel

Keep Bazel or Buck2 when you already have a reliable graph and remote execution.
Improving a rule or the cache can cost less than a migration. Bazel's language
rules can also be a better fit when Struo doesn't support something you need.

Struo's [Bazel adapter](/guide/graph/bazel) is experimental and doesn't replace
Bazel. It reads `MODULE.bazel` or `WORKSPACE` and builds, tests, and runs the rules
it supports. Compare results and check the documented limits before relying on it.

## First experiment

Pick one artifact your team rebuilds often. [Cache one script](/guide/scripted/)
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
want an explicit graph can declare targets in `struo.star` and define their
own target kinds in Starlark.

### Can Struo build an existing Bazel workspace?

Experimentally. Struo reads `MODULE.bazel` or `WORKSPACE`, and builds, tests, and
runs the rules it supports. [Bazel Workspaces](/guide/graph/bazel) shows how to
try it on yours.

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

## Next steps

- [Getting Started](/guide/getting-started): try Struo on a project or a script.
- [Find Your Project Type](/guide/graph/ecosystems): see what Struo reads in your
  project.
- [Bazel](/guide/graph/bazel): try it on a Bazel workspace.
