%{
  title: "Building Cargo workspaces without Cargo",
  description: "Struo reads your Cargo.toml and Cargo.lock as they are, resolves dependencies itself as part of the build graph, and caches every crate. Here is how it works, how it compares with Bazel's Rust rules on the Codex repository, and where Cargo is still faster.",
  authors: ["pedro"]
}
---

When we set out to build Struo, the plan was to bring remote caching and remote execution to the project definitions teams already have, across toolchains, without asking them to rewrite their build first. Rust was part of that plan from the start. More teams are moving to Rust to use compute resources more efficiently in production, and Rust builds are long enough that caching pays off quickly, so we put a lot of focus on making Struo work directly with Cargo workspaces.

Run `struo build` next to your root `Cargo.toml` and Struo compiles every crate with `rustc`, caches each one separately, and shares those results through a remote cache with your teammates and CI. Once that worked, we asked how much further we could push it, and the answer kept leading to the same place: third-party dependencies. This post explains how Struo loads a Cargo workspace into a graph, how dependency resolution fits into that graph and how the Bazel ecosystem handles the same step, what we do to make execution fast, and what the numbers look like on [OpenAI's Codex](https://github.com/openai/codex), a large Rust workspace that already builds with Bazel. That includes the cases where Cargo is still faster.

## Load a graph, then execute it

A build system like Struo works in two steps. First it **loads a graph**: it reads the project's definition and turns it into targets, such as a library or a binary, and the dependencies between them. Then it **executes the graph**: each target becomes one or more actions, commands with declared inputs and outputs, and a scheduler runs them in dependency order, in parallel where it can, reusing cached results where the inputs haven't changed.

Bazel and Buck2 work the same way. Like them, Struo lets you describe targets in [Starlark](/docs/reference/modules) when you want custom build logic, or declare them in `struo.toml`. Unlike them, it also reads the project definitions you already maintain, so you don't have to rewrite your build to get started. For Rust, that's `Cargo.toml` and `Cargo.lock`, read as they are, with no generated files to commit and nothing to keep in sync.

The Cargo support lives in Struo's Starlark prelude, the same layer that supports [Xcode projects](/docs/guide/graph/apple/xcode), [Swift packages](/docs/guide/graph/swift-packages), [Go](/docs/guide/graph/go), and [the other ecosystems](/docs/guide/graph/ecosystems). It parses manifests, applies Cargo's rules for workspace membership, features, renamed dependencies, profiles, patches, and build scripts, and emits one target per crate. Each crate compiles in one `rustc` action, and each build script compiles and runs as actions of its own. The Rust code underneath knows nothing about Cargo. It offers generic primitives, such as decoding TOML, fetching a URL by checksum, and running a command, and it schedules and caches the actions the prelude declares.

## Where third-party dependencies enter the graph

Your workspace's own crates are easy to put in the graph: their manifests are on disk. Third-party crates are harder. Before the build system can create a target for `serde`, it has to know which version the workspace selects, which features are on, on which platforms it's used, and where to download it. That step is dependency resolution, and every build system that builds Cargo projects has to do it somewhere.

Cargo does it inside `cargo build`, before compiling anything. Build systems with their own graph usually do it in a phase ahead of the build, and turn its result into targets.

### How the Bazel ecosystem does it

Bazel's Rust community mostly uses one of two rule sets to bring in Cargo dependencies. We read the source of both to describe them accurately.

**[rules_rust's `crate_universe`](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html)** resolves dependencies inside a Bazel module extension. When it needs to repin, it runs Cargo itself: `cargo fetch` (which downloads every crate in the lockfile), `cargo tree` once per platform pair, and `cargo metadata`, then renders a `BUILD` file for every crate. The result is pinned in a lockfile (`cargo-bazel-lock.json`, or `MODULE.bazel.lock` when you only point it at `Cargo.lock`), and later builds skip Cargo while those inputs are unchanged. Each crate becomes its own repository, downloaded lazily when a target needs it.

**[rules_rs](https://github.com/hermeticbuild/rules_rs)** is newer, and it's what Codex uses. It avoids Cargo's resolver entirely: it reads `Cargo.lock` directly, fetches the sparse index entry of every crate in parallel, and resolves features for all configured platforms in Starlark. It records the index data in `MODULE.bazel.lock`, so later evaluations skip the index, and it also downloads crate archives lazily, one repository per crate.

Both are careful designs, and both share one property: **resolution is a single step that covers the whole graph**. A module extension has to finish before Bazel can analyze any target that uses its repositories, so no crate that depends on third-party code starts compiling until the extension has resolved the whole lockfile, for every configured platform. Bazel overlaps analysis and execution across targets, but this step is a barrier for everything behind it.

The result of that step travels in a file you commit, `MODULE.bazel.lock`, or stays in Bazel's local state; we found no way for Bazel's remote cache to store it. As long as the committed lockfile matches its inputs, a fresh machine skips resolution, though it still fetches every crate archive the build touches, even when every compile is a remote cache hit. When an input changes, the whole extension runs again.

### Resolving inside the graph

That barrier is what we wanted to remove. Instead of a phase that runs before the graph exists, Struo resolves dependencies **as part of the graph**, with the same deferred targets and actions it uses to compile crates. Parts of the graph that depend on resolution start out as placeholders, and each placeholder settles into real targets as soon as the registry data and archives it needs arrive.

To do that without invoking Cargo, Struo reads Cargo's sparse registry index over HTTP, honors the versions pinned in `Cargo.lock`, picks versions with its own solver where the lockfile has none, and downloads each archive by the checksum the lockfile records. A checksum that disagrees with the lockfile fails the build. Struo never writes your lockfile during a build; proposing a new one is a separate, explicit step.

The figure below plays one build of Codex's `codex-execpolicy` binary each way, using a few of its real crates. Switch between Struo and Bazel and between scenarios, or drag the timeline. Durations are illustrative; the measured numbers are further down.

<figure data-part="guide-figure" data-viz="cargo-graph">
<div data-part="cargo-viz-controls">
<div data-part="cargo-viz-group" role="group" aria-label="Build system">
<button type="button" data-part="calc-preset" data-viz-mode="struo" aria-pressed="true">Struo</button>
<button type="button" data-part="calc-preset" data-viz-mode="bazel" aria-pressed="false">Bazel + rules_rs</button>
</div>
<div data-part="cargo-viz-group" role="group" aria-label="Scenario">
<button type="button" data-part="calc-preset" data-viz-scenario="cold" aria-pressed="true">Cold</button>
<button type="button" data-part="calc-preset" data-viz-scenario="remote" aria-pressed="false">Fresh checkout</button>
<button type="button" data-part="calc-preset" data-viz-scenario="leaf" aria-pressed="false">Leaf edit</button>
</div>
</div>
<div data-part="cargo-viz-scroll">
<canvas data-part="cargo-viz-canvas" role="img" aria-label="A dependency graph for codex-execpolicy. With Struo, crates resolve, download, and compile as soon as their own dependencies are ready, and unrelated crates such as codex-tui and rusty_v8 are never touched. With Bazel, a module extension resolves the whole lockfile before any crate compiles."></canvas>
</div>
<div data-part="cargo-viz-transport">
<button type="button" data-part="calc-preset" data-viz-play aria-pressed="true">Pause</button>
<button type="button" data-part="calc-preset" data-viz-replay>Replay</button>
<input type="range" min="0" max="1000" value="0" data-part="cargo-viz-scrubber" data-viz-scrubber aria-label="Timeline" />
</div>
<p data-part="cargo-viz-status" data-viz-status aria-live="polite"></p>
<dl data-part="demo-stats">
<div><dt data-part="demo-label">Unused crates</dt><dd data-viz-stat="unused">Skipped</dd></div>
<div><dt data-part="demo-label">First compile</dt><dd data-viz-stat="compile">0.3s</dd></div>
<div><dt data-part="demo-label">Resolution</dt><dd data-viz-stat="resolution">Per part</dd></div>
</dl>
<figcaption>Each box is a crate. Hover or tap one to see what it's doing. The bottom row belongs to another workspace member that codex-execpolicy doesn't need. On a phone, swipe the graph sideways.</figcaption>
</figure>

Resolving inside the graph has three consequences:

- **A build pulls only the dependencies its actions need.** tracing's lockfile lists 262 external packages, most of them for tests, examples, and other platforms. A workspace build downloads 76 crate archives, down from 214 before this work. Cargo downloads 63 for the same build; we haven't tracked down the remaining 13 yet. On Codex, building `codex-execpolicy` never touches the V8 bindings that other members use.
- **Crates start compiling while others are still resolving and downloading.** Resolution is split into parts, and each part becomes available as soon as the archives it needs arrive. A crate whose dependencies are ready compiles while unrelated archives are still in flight.
- **Resolution itself is cached remotely.** The settled graph, and each resolution step that produced it, is stored in the remote cache under a key that doesn't depend on the checkout path. A fresh CI runner or a new clone restores it instead of reading the registry index again. When a manifest changes, only the steps whose inputs changed run again.

Because resolution is part of the graph, the graph also knows which crate came from where, at which version, with which checksum and features, and which of your targets links it. That's a foundation we want to build on: answering "what ships in this binary" for license compliance, or "which targets are affected" when a crate gets a security advisory, from the same graph that builds your code.

## Make every action cheap to run or skip

Once the graph exists, the work is to run as little as possible and to run the rest as early as possible.

**Cache keys come from what an action reads.** An action's key combines its command line, its environment, the toolchain, and the digests of its inputs. For a workspace crate, the inputs are the files `rustc` reported reading, including anything pulled in with `include_str!`, so editing a README next to a crate doesn't rebuild it. A crate's key includes the digests of its dependencies' outputs, not their inputs, so when a change rebuilds a dependency into identical bytes, its dependents stay cached. Keys don't include the checkout path, so two clones of the same repository at different paths share results.

**Results come from the remote cache before they're needed.** When a build starts from a graph the cache has seen before, Struo looks up action results in batches and starts downloading outputs ahead of the actions that use them. It also defers downloading a cached result's outputs until something needs them, so a crate whose consumers are all cached too doesn't have to be downloaded at all.

**Nothing is loaded ahead of time unless it's needed.** Placeholders stay unresolved until a build needs them. `struo build` settles the parts that libraries and binaries need, and leaves the parts that only tests and examples need for a test run. A plain build doesn't download archives that only `dev-dependencies` use.

**Everything that can run in parallel does.** Downloads are admitted against the memory budget instead of CPU slots, so they don't wait behind compilers. A crate starts compiling as soon as its dependencies' metadata (`.rmeta`) is ready, the way Cargo pipelines compilation. Build scripts compile and run as soon as their own build dependencies are ready, without waiting for the crate's normal dependencies. All of it stays within a memory budget that defaults to two thirds of the machine's memory.

## The numbers

### Codex, against the Bazel build it ships with

[Codex](https://github.com/openai/codex) is a Rust workspace of about 180 packages that its team builds with Bazel 9.3.3 and rules_rs 0.2.3. We built its `codex-execpolicy` binary at commit `6837a0f9` with Struo, with Codex's own Bazel setup (with its disk cache turned off, so every run starts from the state it says), and with Cargo 1.99.1, on one 16-core Linux machine. Struo was built from main with these changes, not a release. Cold and Bazel numbers are single runs; Struo's warm numbers are the range over three no-op builds and five edits, each of which recompiled the edited binary.

| `codex-execpolicy` | Struo | Bazel + rules_rs | Cargo |
| --- | ---: | ---: | ---: |
| Cold, empty caches | **35.5 s** | 145.7 s | stopped after 5 min 21 s |
| Warm, nothing changed | **0.04 s** | 2.49 s | not measured |
| Warm, one source file edited | **0.79 to 0.88 s** | 0.96 s | not measured |

**Cold builds.** Bazel ran 3,987 actions. Its time includes everything Codex's `MODULE.bazel` fetches, including toolchains that Struo and Cargo took from the machine, and we haven't broken it down, so don't read the whole gap as resolution. Cargo never started compiling: Codex patches `v8` to a Git repository, and Cargo clones a patched Git dependency with all its submodules before it compiles anything, even though `codex-execpolicy` doesn't use it. That repository has 22 submodules, about 3.6 GB of Chromium, V8, and ICU, and Cargo was still cloning when we stopped it. Struo resolves the same patch but only fetches what the requested binary reaches.

**Warm builds with nothing changed.** Struo keeps a small process that watches the workspace, so it knows nothing changed and checks a receipt of the last build without reading the files again. With that watcher turned off, the same build takes 1.8 to 1.9 s. We didn't profile Bazel's 2.49 s, which may include restarting its server.

**Warm edits to one source file.** Both tools recompile only the edited binary, about 0.26 s of `rustc` on this machine. Bazel keeps its graph hot in a long-lived JVM server. Struo starts as a fresh CLI process on each build, reads the workspace watcher's change list, loads its stored settled graph directly when only source files changed, skips re-validating untouched manifests and graph structure, and checks cached dependency outcomes without copying their inherited input tables. That brings the full 1,910-target closure to 0.79 to 0.84 s when the environment matches the prior build (and 0.85 to 0.88 s when host tool probes re-run), beating Bazel's 0.96 s.

### Where Cargo is still faster

Two comparisons where Cargo stays ahead come from smaller workspaces. On cold builds with an empty cache, Struo ties Cargo's default settings on tracing and regex, but is 13% slower than Cargo run the way CI usually runs it, with `CARGO_INCREMENTAL=0` (see below). And on [our rust-analyzer benchmark](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer), with incremental compilation turned on, an edit to the leaf crate took Struo 3.23 seconds against Cargo's 2.42, and an edit to a core crate took 10.69 seconds against 8.62. That benchmark ran on Struo 3.1.1 before the warm-edit fast path above, so it doesn't reflect these changes yet, and Struo still compiles each crate without rustc's local incremental cache so outputs stay shareable across machines.

### tracing and regex, against Cargo and crate_universe

We also built every library and binary of two smaller workspaces, [tracing](https://github.com/tokio-rs/tracing) and [regex](https://github.com/rust-lang/regex), with Cargo, Struo, and Bazel 9.3.3 using rules_rust 0.75.0's `crate_universe`. Everything ran on one 16-core Linux machine with rustc 1.100.1 and each project's dev profile. Times are medians of five rounds, with tool order rotating between rounds. The [benchmark directory](https://github.com/tuist/struo/tree/main/benchmarks/cargo-resolution) has the harness, the generated Bazel ports, every raw sample, and the caveats in more detail. Struo was built from `main` at [`0a9226d1`](https://github.com/tuist/struo/commit/0a9226d157c2ce6ff50ba7e1a830592705d90832).

Neither project commits a `Cargo.lock`, so we generated one and gave every tool the same file. Bazel needs `BUILD` files, which we generated from what `cargo build --workspace` selects. These ports are ours, not the projects', and a Bazel setup tuned by someone who knows it well may do better.

**With nothing cached, Struo is close to Cargo.** Each build starts with empty caches and downloads crates from crates.io, with toolchains already installed.

| Cold build | tracing | regex |
| --- | ---: | ---: |
| Cargo | 7.00 s | 14.46 s |
| Cargo, `CARGO_INCREMENTAL=0` | **5.90 s** | **12.76 s** |
| Struo | 6.67 s | 14.47 s |
| Bazel, resolving | 31.33 s | 22.47 s |
| Bazel, committed `MODULE.bazel.lock` | 21.62 s | 20.78 s |

Struo ties Cargo's default configuration and is 13% slower than Cargo without incremental compilation. The machine was noisy, so read these as ties within about a second: Cargo's own tracing builds ranged from 4.7 to 9.2 seconds. On regex, the first compile starts 0.3 seconds into the build, and 12 to 15 compiles start before the last archive arrives. That didn't change the wall time, because on this network every archive lands in under two seconds and compiling dominates.

**On a fresh checkout with a shared cache, Struo restores in about a second.** One untimed build seeds each tool's shared cache from another checkout. Each timed build is a fresh clone at a different path with empty local state, reaching the cache through a proxy that adds a 2 ms round trip, like a CI runner in the cache's cloud region. Cargo has no shared cache, so it keeps the registry an earlier build downloaded, as a CI cache of `~/.cargo` would, and compiles everything.

| Fresh checkout, warm shared cache | tracing | regex |
| --- | ---: | ---: |
| Cargo, warm `~/.cargo` | 4.90 s | 15.37 s |
| Struo | **1.08 s** | **0.53 s** |
| Bazel, committed `MODULE.bazel.lock` | 7.23 s | 5.51 s |
| Bazel, plus every crate archive in its repository cache | 5.09 s | 5.40 s |

Struo reads no registry index and downloads no crate archives in these builds; resolution and compiled crates all come from the shared cache. Bazel's time includes starting its server, as it would on a fresh CI runner. Struo isn't lighter on every axis: on tracing it downloaded 57 MB from the cache against Bazel's 40 MB. On regex it downloaded 94 MB against Bazel's 170 MB.

**After a manifest edit, Struo reruns only what changed.** The same setup, after appending a comment to one member's `Cargo.toml`. Dependencies don't change, but every tool sees an edited manifest.

| Manifest edit, warm shared cache | tracing | regex |
| --- | ---: | ---: |
| Cargo, warm `~/.cargo` | 3.74 s | 16.13 s |
| Struo | **2.37 s** | **0.90 s** |
| Bazel, committed `MODULE.bazel.lock` | 7.72 s | 6.47 s |

Struo reran the resolution steps that read the edited manifest and restored the rest. Bazel reran its whole module extension, which spent 3.4 seconds rerunning Cargo for the tracing workspace; that overlaps with other work, so it adds less end to end.

## Try it, and break it

From a directory with a `Cargo.toml`:

```sh
struo build
struo test
```

Install Struo by following the [getting started guide](/docs/guide/getting-started), and read the [Rust guide](/docs/guide/graph/rust) for how the graph maps to Cargo's concepts and how to connect a remote cache.

Cargo has a lot of surface, and we don't cover all of it yet. Some gaps we know about: custom profiles, `panic` and `lto` settings, `[replace]`, artifact dependencies, and doctests. The [limitations section](/docs/guide/graph/rust#limitations) keeps the current list.

If your workspace fails to load or builds something different from what Cargo builds, run `struo query graph-repro`. It exports your manifests with every other file emptied, plus a drafted issue, so you can report the problem without sharing your source code. Open an issue on [GitHub](https://github.com/tuist/struo/issues) with it attached. Every one of those reports turns into a fixture, and we'd love to have yours.
