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

We wanted to schedule and cache dependency preparation alongside compilation. Struo represents that preparation with deferred targets and actions. A deferred target starts as a placeholder and expands into concrete targets when its required inputs arrive.

To do that without invoking Cargo, Struo reads Cargo's sparse registry index over HTTP and resolves versions with its own solver, preferring compatible versions from `Cargo.lock`. With registry versions pinned, it can start downloading locked sources while version selection runs. Compilation uses the settled selection: Struo then expands ready parts of the graph, without waiting for unrelated archives. It verifies downloaded registry archives against their lockfile or registry checksums. A checksum mismatch fails the build. Struo does not rewrite your lockfile during a build; updating it is a separate command.

The graph below illustrates resolution, downloads, and compilation inside Struo's graph. Crates on an unrelated branch stay out of the build. It is a schematic, not a measured execution trace; the Codex timings follow below.

<figure data-part="guide-figure" data-viz="cargo-graph">
<div data-part="cargo-viz-scroll">
<canvas data-part="cargo-viz-canvas" role="img" aria-label="Schematic of Struo resolving, downloading, and compiling dependencies, with an unused branch skipped."></canvas>
</div>
<figcaption>Each box represents a crate. The bottom row is an unused branch. Timings and edges are illustrative. On a phone, swipe the graph sideways.</figcaption>
</figure>

Putting dependency preparation in the graph lets us:

- **Skip unused archives.** Struo selects registry archives for the requested graph, although locked-source prefetching can fetch extra sources if the final selection differs. Git patches can still require a repository fetch to read their manifests: on Codex, Struo shallow-fetched the patched V8 repository without its submodules, while Cargo fetched those too.
- **Compile while unrelated sources download.** After version selection settles, Struo expands graph parts as their required manifests arrive. A crate whose definitions and compiler dependencies are ready can compile while unrelated archives are still in flight. Some configurations, including explicit build-script source mappings, keep a broader manifest barrier.
- **Reuse dependency preparation through the remote cache.** Struo caches complete and partial settled graphs and individual expansion steps under portable keys. A fresh CI runner or a new clone can restore and validate those entries. A manifest edit invalidates the preparation that depends on it, while unchanged steps can remain reusable.

During resolution, Struo records selected versions and features, source origins and registry checksums, along with the edges connecting crates to their consumers. That gives us a foundation to answer "what ships in this binary" for license audits, or "which targets are affected" when a crate gets a security advisory, from the same graph that builds the code.

## Remote caching, prefetching, and parallel execution

The scheduler applies the same rules to dependency preparation and compilation: reuse work when its inputs match, then overlap the actions that remain.

An action's cache key hashes its command line, environment, toolchain, and input digests. For workspace compilation, Struo tracks the files `rustc` reports reading, including `include_str!` inputs, rather than treating every file beside the crate as a compiler input. Each crate hashes the outputs it consumes from dependencies rather than their inputs: if an edit rebuilds a dependency into identical bytes, its dependents stay cached. Keys normalize the checkout path so clones at different paths can share cache entries. Outputs that embed a checkout path can still require a rebuild; the [Rust caching guide](/docs/guide/graph/rust#confirm-caching) explains those cases.

On a build whose graph the cache has seen before, Struo batches action lookups and prefetches outputs ahead of the actions that need them. It also skips downloading outputs whose downstream consumers are cache hits, avoiding transfers for intermediate crates the build won't touch. Deferred placeholders expand when a requested target needs them, so `struo build` does not have to finish loading test and example targets before building libraries and binaries.

For actions that miss the cache, downloads draw from Struo's memory budget instead of CPU slots so network fetches don't queue behind compilers. For eligible library actions, Struo can start consumers once their dependencies emit `.rmeta` metadata, using the same pipelining principle as Cargo. Build scripts compile and run once their own build dependencies finish, without waiting on the crate's normal dependencies. The scheduler admits concurrent work against a memory budget that defaults to two thirds of the memory visible to the host or container.

## Benchmarks: Struo vs. Cargo on OpenAI's Codex

We tested those choices on the root [Codex](https://github.com/openai/codex) CLI at commit `6837a0f9`, including its TUI, app server, and core crates. The published [Struo 3.5.1 release](https://github.com/tuist/struo/releases/tag/3.5.1) and Cargo 1.99.1 ran on the same Linux host with 16 logical CPUs, a 29.5 GiB workload memory limit, and physical ext4 storage. Both used Rust 1.99.1, the project's development profile, and mold 2.37.1 with 16 linker threads.

Cargo kept its native incremental compilation and retention policy. We measured Struo with its default stateless compiler policy and with [managed incremental state](/docs/guide/graph/rust#local-incremental-compilation) enabled; both kept Struo's local cache and resident filesystem watcher. To fit the experiment on disk, we set Struo's cache collection target to 4 GiB and its managed-state limit to 2 GiB. We did not set a size cap on Cargo's state.

Warm values are medians of successive runs, alternating tool order and retaining each route's state. Cold values are single observations. Edit rows exclude Struo's between-round cache collection; the retained report includes its costs and collection-inclusive medians.

| Root `codex` CLI | Struo 3.5.1 | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, stateless, one observation | **437.8 s** | 1,057.5 s |
| Unchanged, stateless, 6 pairs | **0.116 s** | 1.314 s |
| Unchanged, managed state, 20 pairs | **0.100 s** | 1.039 s |
| CLI entry-point edit, stateless, 6 pairs | 17.721 s | **12.522 s** |
| CLI entry-point edit, managed state, 20 pairs | 13.813 s | **12.636 s** |
| Shared-library edit, stateless, 6 pairs | 265.164 s | **78.223 s** |
| Shared-library edit, managed state, 6 pairs | 325.086 s | **89.991 s** |

Struo finished the empty-cache build sooner in this run and returned unchanged builds in about a tenth of a second. Cargo won all four paired edit comparisons. We measured Cargo separately for each row, so comparing rows doesn't tell us how much difference a compiler setting made.

Why did the shared-library edit take more than five minutes with incremental compilation enabled? Our 2 GiB limit left rustc with no previous state for any of the 41 crates it rebuilt on each edit. In a [separate Struo run with 16 GiB](https://github.com/tuist/struo/tree/main/benchmarks/codex/runs/2026-12-16-3.5.1-state-budget), all 41 kept their state. The three edits took 85.2, 86.8 and 78.4 seconds. We didn't rerun Cargo alongside them. The CLI entry-point edits fit within 2 GiB and had no such evictions.

The cold observations include dependency downloads. Cargo fetched the patched V8 repository and its submodules; Struo shallow-fetched it without the submodules. Neither compiled V8 for this binary. Cargo ran first, and we did not control network conditions or OS page caches. These local-cache experiments do not measure remote-cache performance or establish a speedup across Rust projects.

We validated each edit's `black_box` marker, binary hash, and `--version`, then checked reverts and missing-output recovery. We did not run Codex's test suite.

The [retained benchmark](https://github.com/tuist/struo/tree/main/benchmarks/codex/runs/2026-12-16-3.5.1) includes reproduction instructions, release checksums, every sample, and validation logs, including an aborted disk-capacity attempt kept separate from the rerun. No slower sample was removed from a completed population.

## Try Struo on your Cargo workspace

From a directory with a `Cargo.toml`:

```sh
struo build
struo test
```

Install Struo with the [getting started guide](/docs/guide/getting-started), and read the [Rust guide](/docs/guide/graph/rust) for how the graph maps to Cargo's concepts and how to connect a remote cache.

Cargo has a wide surface, and Struo does not cover all of it yet; the [Rust guide](/docs/guide/graph/rust#manage-dependencies) says what to do in each case it does not cover.

Join us on [Discord](https://discord.gg/fTpB5e3rRp) and tell us about any gaps you hit between Struo and Cargo, or ideas for where we can push performance further. If your workspace fails to load or diverges from Cargo, run `struo query graph-repro` to export your manifests (with source files emptied) and share it on Discord or in a [GitHub issue](https://github.com/tuist/struo/issues). Come help us make Rust projects build insanely fast.
