%{
  title: "Building Cargo workspaces without Cargo",
  description: "Struo builds Cargo workspaces from Cargo.toml and Cargo.lock, resolves third-party crates inside the build graph, and caches each crate across your team and CI.",
  authors: ["pedro"]
}
---

From the start, we planned to bring remote caching and remote execution to the project definitions teams maintain across toolchains, without asking them to rewrite their build first. Rust was part of that plan from day one. Teams move to Rust to get more work out of their production hardware, and Rust builds run long enough that caching pays off fast, so we focused on making Struo work with existing Cargo workspaces.

Run `struo build` next to your root `Cargo.toml` and Struo compiles each crate with `rustc`, caches each build unit on its own, and shares those outputs through a remote cache with your teammates and CI. Once that worked, we looked at how much further we could push build times, and turned to third-party dependencies.

<div data-part="video-embed">
<iframe src="https://www.youtube-nocookie.com/embed/_uym4Mtuzpo" title="Cargo workspaces without Cargo (Struo)" loading="lazy" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share" referrerpolicy="strict-origin-when-cross-origin" allowfullscreen></iframe>
</div>

## Loading and executing a Cargo workspace graph

A build system like Struo works in two steps. First it loads a graph: it reads the project's definition and turns it into targets, such as a library or a binary, and the dependencies between them. Then it executes the graph: each target becomes one or more actions, commands with declared inputs and outputs, and a scheduler runs them in dependency order, in parallel, reusing cached results whenever inputs match.

Struo lets you write targets in [Starlark](/docs/reference/modules) for custom build logic or declare them in `struo.toml`. It also reads existing project definitions as they are. For Rust, Struo reads `Cargo.toml` and `Cargo.lock` with no generated files to commit.

Cargo support lives in Struo's Starlark prelude, the same layer that handles [Xcode projects](/docs/guide/graph/apple/xcode), [Swift packages](/docs/guide/graph/swift-packages), [Go](/docs/guide/graph/go), and [other ecosystems](/docs/guide/graph/ecosystems). It parses manifests and turns workspace membership, features, renamed dependencies, profiles, patches, and build scripts into targets. A library or binary compiles in a `rustc` action; different feature sets or host and target contexts can require separate compilations. Each build script compiles and runs in actions of its own. The engine exposes generic primitives like TOML decoding, checksummed HTTP fetches, and command execution, then schedules and caches the actions the prelude emits.

## Where Cargo third-party dependencies enter the graph

Parsing your workspace's `Cargo.toml` files gives the prelude what it needs to emit targets for your own crates, since their manifests and source files sit on disk. Those same manifests also declare third-party dependencies like `serde` that are not in the repository. Before Struo can emit a target for `serde`, it needs to know which version the workspace selects, which features are enabled, which platforms use it, and where to download the archive. Any build system that compiles Cargo projects has to resolve those crates before it can schedule them.

Cargo resolves dependencies before compiling. That preparation can include fetching Git dependencies from workspace patches even when the selected binary will not use them. On Codex, Cargo fetched a patched V8 repository and its submodules, although the requested binary did not compile V8.

### How Struo resolves dependencies inside the build graph

We wanted to schedule and cache dependency preparation alongside compilation. Struo resolves dependencies inside the graph itself, using deferred targets and actions. Subgraphs that depend on resolution start as placeholders, and each placeholder expands into concrete targets when its registry metadata and archives arrive.

To do that without invoking Cargo, Struo reads Cargo's sparse registry index over HTTP, honors the versions pinned in `Cargo.lock`, and picks versions with its own solver where the lockfile has none. It verifies downloaded registry archives against their lockfile or registry checksums. A checksum mismatch fails the build. Struo does not rewrite your lockfile during a build; updating it is a separate command.

The graph below illustrates resolution, downloads, and compilation inside Struo's graph. Crates on an unrelated branch stay out of the build. It is a schematic, not a measured execution trace; the Codex timings follow below.

<figure data-part="guide-figure" data-viz="cargo-graph">
<div data-part="cargo-viz-scroll">
<canvas data-part="cargo-viz-canvas" role="img" aria-label="Schematic of Struo resolving, downloading, and compiling dependencies, with an unused branch skipped."></canvas>
</div>
<figcaption>Each box represents a crate. The bottom row is an unused branch. Timings and edges are illustrative. On a phone, swipe the graph sideways.</figcaption>
</figure>

Resolving inside the graph changes three things about a build:

- **Skip unused archives.** Struo downloads registry archives for the requested build graph. Git patches can still require a repository fetch to read their manifests: on Codex, Struo shallow-fetched the patched V8 repository without its submodules, while Cargo fetched those too.
- **Compiling starts before resolution finishes.** Resolution splits into independent pieces, and each piece opens up as soon as its archives arrive. A crate whose dependencies are ready compiles while unrelated archives are still in flight.
- **Resolution lives in the remote cache.** Struo caches the settled graph and resolution steps under keys independent of the checkout path. With a populated remote cache, a fresh CI runner or a new clone can restore those entries instead of fetching registry metadata again. A manifest edit invalidates the resolution work that depends on it, while unaffected pieces remain reusable.

Because resolution lives in the graph, the graph records where each crate came from, its version, checksum, and enabled features, and which targets link it. That gives us a foundation to answer "what ships in this binary" for license audits, or "which targets are affected" when a crate gets a security advisory, from the same graph that builds the code.

## Remote caching, prefetching, and parallel execution

Once dependency preparation shares the build graph, the scheduler can reuse its cached results and overlap independent work. Build speed then comes down to skipping actions and overlapping the work that remains.

An action's cache key hashes its command line, environment, toolchain, and input digests. For a workspace crate, Struo uses the files `rustc` reports reading, including files pulled in with `include_str!`, so editing an unread README next to a crate leaves its key unchanged. Each crate hashes the outputs it consumes from dependencies rather than their inputs: if an edit rebuilds a dependency into identical bytes, its dependents stay cached. Keys normalize the checkout path so clones at different paths can share cache entries. Outputs that embed a checkout path can still require a rebuild; the [Rust caching guide](/docs/guide/graph/rust#confirm-caching) explains those cases.

On a build whose graph the cache has seen before, Struo batches action lookups and prefetches outputs ahead of the actions that need them. It also skips downloading outputs whose downstream consumers are cache hits, avoiding transfers for intermediate crates the build won't touch. Deferred placeholders stay unresolved until a build asks for them, so `struo build` settles the targets that libraries and binaries need and skips `dev-dependencies` archives used only by tests and examples.

For actions that miss the cache, downloads draw from Struo's memory budget instead of CPU slots so network fetches don't queue behind compilers. For eligible library actions, Struo can start consumers once their dependencies emit `.rmeta` metadata, using the same pipelining principle as Cargo. Build scripts compile and run once their own build dependencies finish, without waiting on the crate's normal dependencies. The scheduler admits concurrent work against a memory budget that defaults to two thirds of the memory visible to the host or container.

## Benchmarks: Struo vs. Cargo on OpenAI's Codex

To see how those choices hold up on a large workspace, we benchmarked [Codex](https://github.com/openai/codex) at commit `6837a0f9` on a 16-CPU x86_64 Linux machine with 43 GiB of RAM. We used the published Struo 3.3.0 release and Cargo 1.99.1 to build the root `codex` CLI, a roughly 1.5 GB debug binary linking the TUI, app server, and core crates.

Both tools ran sequentially on the same host, from clean copies of the same source, with the same `rustc 1.99.1` compiler and bundled linker. Both used the development profile with no optimization and line-table debug information. Cargo kept its default incremental compiler state; Struo kept its default local cache and resident filesystem watcher. Warm numbers are medians of three successive runs, retaining each tool's own state.

| `codex` (root CLI binary) | Struo 3.3.0 | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, empty downloads and build caches | Failed after 35.8 s | 9 min 29 s |
| Warm, nothing changed | **44.8 ms** | 426.2 ms |
| Warm, CLI entry point edited | 9.412 s | **6.434 s** |

Struo's unchanged-build check was about 9.5 times faster in these samples. Cargo rebuilt the edited CLI sooner. Struo's median edit spent about 6.1 s in the compiler and linker command, plus graph checks, build-script work, dispatch, and caching the output. The edits inserted a distinct `black_box` string each time; we checked that each rebuilt binary contained its marker and that every binary ran `--version` successfully. Those checks do not establish full behavioral equivalence with Cargo.

The cold run also exposed a reliability problem: Struo stopped after a 30-second download stall. A single resume completed in another 224.9 s, but that is not a successful single-shot cold build, so we make no cold-build speedup claim. Cargo completed its cold build in one invocation, including fetching V8's submodules.

In a separate cache-reuse check, Struo built a second checkout in 20.0 s, with 3,538 action-cache hits and 17 misses. This used a shared local cache on the same host, not a remote service over a network, and was not a zero-rebuild restore. We did not measure Cargo in a second checkout.

Both tools used memory-backed storage. Cargo's first attempt filled the output filesystem, so we reran it from empty caches with its downloads on a separate memory-backed mount; those capacity failures are retained but excluded from performance results. The runs share a host and compiler, but storage placement differed, order was not alternated, and network conditions were uncontrolled. One cold observation and three warm samples describe this workload, not Rust builds in general.

The [Codex benchmark directory](https://github.com/tuist/struo/tree/main/benchmarks/codex) contains the executed harnesses, release checksums, raw timings, logs, edit patches, validation results, and reproduction instructions. These measurements give us concrete work to do on local-edit overhead and download reliability as we expand Cargo support.

## Try Struo on your Cargo workspace

From a directory with a `Cargo.toml`:

```sh
struo build
struo test
```

Install Struo with the [getting started guide](/docs/guide/getting-started), and read the [Rust guide](/docs/guide/graph/rust) for how the graph maps to Cargo's concepts and how to connect a remote cache.

Cargo has a wide surface, and Struo does not cover all of it yet; the [limitations section](/docs/guide/graph/rust#limitations) tracks the current gaps.

Join us on [Discord](https://discord.gg/fTpB5e3rRp) and tell us about any gaps you hit between Struo and Cargo, or ideas for where we can push performance further. If your workspace fails to load or diverges from Cargo, run `struo query graph-repro` to export your manifests (with source files emptied) and share it on Discord or in a [GitHub issue](https://github.com/tuist/struo/issues). Come help us make Rust projects build insanely fast.
