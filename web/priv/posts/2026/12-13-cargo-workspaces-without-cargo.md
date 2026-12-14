%{
  title: "Building Cargo workspaces without Cargo",
  description: "Struo reads Cargo.toml and Cargo.lock as they are, resolves third-party dependencies inside the build graph, and caches each crate. How graph loading, in-graph resolution, and execution compare against Bazel on OpenAI's Codex.",
  authors: ["pedro"]
}
---

When we set out to build Struo, we planned to bring remote caching and remote execution to the project definitions teams maintain across toolchains, without asking them to rewrite their build first. Rust was part of that plan from the start. Teams move to Rust to get more work out of their production hardware, and Rust builds run long enough that caching pays off fast, so we focused on making Struo work with existing Cargo workspaces.

Run `struo build` next to your root `Cargo.toml` and Struo compiles each crate with `rustc`, caches each build unit on its own, and shares those outputs through a remote cache with your teammates and CI. Once that worked, we looked at how much further we could push build times, and turned to third-party dependencies.

## Load a graph, then execute it

A build system like Struo works in two steps. First it loads a graph: it reads the project's definition and turns it into targets, such as a library or a binary, and the dependencies between them. Then it executes the graph: each target becomes one or more actions, commands with declared inputs and outputs, and a scheduler runs them in dependency order, in parallel, reusing cached results whenever inputs match.

Bazel and Buck2 follow the same two-step model. Struo also lets you write targets in [Starlark](/docs/reference/modules) for custom build logic or declare them in `struo.toml`, and on top of that it reads existing project definitions as they are. For Rust, Struo reads `Cargo.toml` and `Cargo.lock` with no generated files to commit.

Cargo support lives in Struo's Starlark prelude, the same layer that handles [Xcode projects](/docs/guide/graph/apple/xcode), [Swift packages](/docs/guide/graph/swift-packages), [Go](/docs/guide/graph/go), and [other ecosystems](/docs/guide/graph/ecosystems). It parses manifests, applies Cargo's rules for workspace membership, features, renamed dependencies, profiles, patches, and build scripts, and emits one target per crate. Each crate compiles in one `rustc` action; each build script compiles and runs in actions of its own. The Rust engine underneath knows nothing about Cargo. It exposes generic primitives like TOML decoding, checksummed HTTP fetches, and command execution, and it schedules and caches the actions the prelude emits.

## Where third-party dependencies enter the graph

Parsing your workspace's `Cargo.toml` files gives the prelude what it needs to emit targets for your own crates, since their manifests and source files sit on disk. Those same manifests also declare third-party dependencies like `serde` that are not in the repository. Before the build system can emit a target for `serde`, it has to know which version the workspace selects, which features are on, on which platforms it's used, and where to download it. Any build system that compiles Cargo projects has to resolve those crates before it can schedule them.

Cargo runs resolution inside `cargo build` before compiling. Build systems with their own graph run it in a separate phase ahead of the build and turn the output into targets.

### How the Bazel ecosystem does it

Teams building Rust with Bazel pick between two rule sets for Cargo dependencies.

[rules_rust's `crate_universe`](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html) resolves dependencies inside a Bazel module extension. When it repins, it runs `cargo fetch` (downloading every crate in the lockfile) and `cargo metadata`, resolves features across every configured host and target platform using Cargo's resolver (or `cargo tree` on older releases), and renders a `BUILD` file for each crate. It writes the result to a lockfile (`cargo-bazel-lock.json`, or `MODULE.bazel.lock` when pointed at `Cargo.lock`), so later builds skip repinning while those inputs stay unchanged. Each crate becomes its own repository, fetched on demand when a target needs it.

[rules_rs](https://github.com/hermeticbuild/rules_rs) is newer and is what Codex uses. It runs `cargo metadata --no-deps` to read workspace manifests and skips Cargo's third-party resolver: it parses `Cargo.lock`, fetches the sparse index entry of each crate in parallel, and resolves features for all configured platforms in Starlark. It stores that index metadata in `MODULE.bazel.lock` so later evaluations skip those network fetches, and downloads crate archives on demand, one repository per crate.

In both rule sets, resolution is a single step covering the whole graph. A module extension must finish before Bazel can analyze any target that references its repositories, so no crate with third-party dependencies starts compiling until the extension resolves the full lockfile across all configured platforms. Bazel overlaps analysis and execution across targets, yet this extension boundary blocks everything behind it.

Module extension state travels in committed lockfiles (`MODULE.bazel.lock` or `cargo-bazel-lock.json`) or stays in Bazel's local cache; Bazel's remote cache does not store extension evaluations. When those lockfiles match their inputs, a fresh machine avoids repinning or hitting the registry index over the network, though a reproducible extension like `rules_rs` still runs its Starlark resolution locally from those cached facts. By default, a fresh machine also downloads each crate archive the build touches even when all compiles hit the remote cache (Bazel 9's opt-in `--experimental_remote_repo_contents_cache`, which Codex enables, can serve reproducible crate repositories from the remote cache on demand instead). Change an input and the whole extension reruns.

### Resolving inside the graph

We built Struo to remove that barrier. Instead of a phase that runs before the graph exists, Struo resolves dependencies inside the graph itself, using the same deferred targets and actions that compile crates. Subgraphs that depend on resolution start as placeholders, and each placeholder expands into concrete targets as soon as its registry metadata and archives arrive.

To do that without invoking Cargo, Struo reads Cargo's sparse registry index over HTTP, honors the versions pinned in `Cargo.lock`, picks versions with its own solver where the lockfile has none, and downloads each archive by the checksum the lockfile records. A checksum mismatch fails the build. Struo does not rewrite your lockfile during a build; updating it is a separate command.

The animation below compares one build of `codex-execpolicy` (Codex's standalone command-policy CLI) in Struo and Bazel, using a slice of its real dependency graph. Switch between tools and scenarios, or drag the scrubber. The durations are illustrative; measured numbers follow below.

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

Resolving inside the graph changes three things about a build:

- A build pulls only the dependencies its actions reach. tracing's lockfile lists 262 external packages, most of them for tests, examples, and other platforms. A workspace build in Struo downloads 76 crate archives, down from 214 before in-graph resolution (Cargo downloads 63 for the same build; we have not tracked down the remaining 13). On Codex, building `codex-execpolicy` leaves the V8 bindings used by other workspace members untouched.
- Crates start compiling while others are still resolving and downloading. Resolution splits into independent pieces, and each piece opens up as soon as its archives arrive. A crate whose dependencies are ready compiles while unrelated archives are still in flight.
- The remote cache stores resolution alongside compiled outputs. Struo caches both the settled graph and each resolution step under keys independent of the checkout path. A fresh CI runner or a new clone restores those entries instead of hitting the registry index again. Edit a manifest and only the resolution steps reading that manifest rerun.

Because resolution lives in the graph, the graph records where each crate came from, its version, checksum, and enabled features, and which targets link it. That gives us a foundation to answer "what ships in this binary" for license audits, or "which targets are affected" when a crate gets a security advisory, from the same graph that builds the code.

## Make every action cheap to run or skip

An action's cache key hashes its command line, environment, toolchain, and input digests. For a workspace crate, the inputs are the files `rustc` reports reading, including files pulled in with `include_str!`, so editing a README next to a crate leaves its key unchanged. Each crate hashes the outputs of its dependencies rather than their inputs: if an edit rebuilds a dependency into identical bytes, its dependents stay cached. Keys omit the checkout path, so two clones of the same repository at different paths share cache entries.

When a build starts from a graph the cache has seen before, Struo batches action lookups and fetches outputs ahead of the actions that need them. It also skips downloading outputs whose downstream consumers are cached hits, avoiding transfers for intermediate crates the build won't touch.

Deferred placeholders stay unresolved until a build asks for them. Running `struo build` settles the targets that libraries and binaries need and leaves test-only and example-only subgraphs untouched, so a plain build skips `dev-dependencies` archives.

Downloads draw from Struo's memory budget instead of CPU slots, so network fetches don't queue behind compilers. A crate starts compiling as soon as its dependencies emit `.rmeta` metadata, matching Cargo's pipelining. Build scripts compile and run once their own build dependencies finish, without waiting on the crate's normal dependencies. All concurrent work stays inside a memory budget that defaults to two thirds of host memory.

## The numbers on Codex

[Codex](https://github.com/openai/codex) is a Rust workspace of about 180 packages that OpenAI builds with Bazel 9.3.3 and rules_rs 0.2.3. We benchmarked commit `6837a0f9` on a 16-core Linux machine with a 20 GB root disk, comparing Struo (built from `main`) against Codex's Bazel setup (with its disk cache disabled) and Cargo 1.99.1.

We measured two binaries in the workspace: the root `codex` CLI binary (which links the TUI, app server, and core crates into a 1.4 to 1.5 GB debug binary) and `codex-execpolicy` (Codex's standalone command-policy CLI, a smaller binary that leaves out `codex-core`, `codex-tui`, and the V8 bindings). Cold times are single runs; warm times are the range over three runs per tool (five edits for Struo on `codex-execpolicy`).

| `codex` (root CLI binary) | Struo | Bazel + rules_rs | Cargo |
| --- | ---: | ---: | ---: |
| Cold, empty caches | **7 min 25 s** | >10 min 56 s (filled 20 GB disk) | stopped at 5 min 21 s |
| Warm, nothing changed | **0.04 to 0.06 s** | 0.68 to 1.23 s | not measured |
| Warm, one source file edited | **15.2 to 15.7 s** | 33.0 to 38.7 s | not measured |

| `codex-execpolicy` (command-policy CLI) | Struo | Bazel + rules_rs | Cargo |
| --- | ---: | ---: | ---: |
| Cold, empty caches | **35.5 s** | 145.7 s | stopped at 5 min 21 s |
| Warm, nothing changed | **0.04 s** | 2.49 s | not measured |
| Warm, one source file edited | **0.79 to 0.88 s** | 0.96 s | not measured |

From empty caches, Struo built the root `codex` binary in 7 min 25 s (444.6 s), running 3,555 actions (1,154 `rustc` invocations) across 4,628 targets and using 9.7 GB in `.struo` plus 3.1 GB in its cache directory. Bazel's cold build of `//codex-rs/cli:codex` (12,174 actions) passed 10 min 56 s (655.9 s) at 11,997 actions before filling the 20 GB root disk, because its external repositories and build outputs needed about 14 GB. Moving Bazel's external repositories and exec-configuration outputs onto tmpfs let it finish the remaining 177 actions (`codex-core`, `codex-tui`, and linking `codex`), adding another 7 minutes. On `codex-execpolicy`, both tools fit on disk: Struo finished in 35.5 s and Bazel in 145.7 s across 3,987 actions. Bazel's cold times include fetching the toolchains declared in `MODULE.bazel` that Struo and Cargo took from the host, so read the gap as end-to-end cold time rather than resolution alone. Cargo did not reach compilation on either target: Codex patches `v8` to a Git repository with 22 submodules (about 3.6 GB of Chromium, V8, and ICU), and Cargo clones all of it before compiling anything, even when the requested binary doesn't use it. Struo resolves the same patch and fetches only what the target reaches.

When nothing changed, Struo's workspace watcher checks a receipt of the prior build and exits in 0.04 to 0.06 s on both targets (1.8 to 1.9 s on `codex-execpolicy` with the watcher disabled). Bazel took 0.68 to 1.23 s across three runs on `codex` and 2.49 s on `codex-execpolicy` (which may include a server restart).

Editing one source file recompiles and links only the leaf binary. On `codex`, three edits to the CLI entry point (`cli/src/main.rs`) took Struo 15.2 to 15.7 s (about 10.2 s in `rustc` and linking the 1.5 GB binary, 1.6 s hashing it into the cache, 2.4 s checking 4,625 cached targets, and 0.2 s loading the stored settled graph; an earlier three-run pass where the CLI crate's two build scripts stayed cached took 13.9 to 14.6 s). Bazel took 33.0 to 38.7 s with its default disk-backed `linux-sandbox`, and 19.1 to 20.4 s when we moved Bazel's sandbox onto tmpfs in RAM; Codex's Bazel setup also links with `--gc-sections` and `--icf=safe`, which adds linker work on a 1.4 GB debug binary. On `codex-execpolicy`, where `rustc` takes about 0.26 s, Struo starts as a fresh CLI process, reads the watcher's change list, loads its stored graph without re-validating untouched manifests, and checks 1,910 cached targets in 0.79 to 0.88 s, beating Bazel's 0.96 s even though Bazel keeps its graph in a resident JVM.

## Try it, and break it

From a directory with a `Cargo.toml`:

```sh
struo build
struo test
```

Install Struo by following the [getting started guide](/docs/guide/getting-started), and read the [Rust guide](/docs/guide/graph/rust) for how the graph maps to Cargo's concepts and how to connect a remote cache.

Cargo has a wide surface, and Struo does not cover all of it yet. Known gaps include custom profiles, `panic` and `lto` settings, `[replace]`, artifact dependencies, and doctests. The [limitations section](/docs/guide/graph/rust#limitations) tracks the current list.

If your workspace fails to load or builds something different from Cargo, run `struo query graph-repro`. It exports your manifests with every other file emptied, plus a drafted issue, so you can report the problem without sharing source code. Open an issue on [GitHub](https://github.com/tuist/struo/issues) with it attached; we turn those reports into test fixtures so each fixed workspace stays working.
