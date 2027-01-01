%{
  title: "Struo vs mr boxington (mbx): Rust build caching compared",
  tool: "mr boxington",
  description: "mr boxington keeps Cargo in charge and caches each compiler call; Struo plans the build from Cargo.toml and caches every step. A head-to-head ripgrep benchmark and where each is ahead.",
  brings: "A shared cache under plain `cargo`, machine-wide compile scheduling, and self-pruning `target/` directories.",
  evaluate: "Whether Cargo should keep planning the build, whether you need remote execution or other languages, and how often builds run side by side.",
  reviewed: "2026-12-20",
  order: 1
}
---

**mr boxington and Struo both reuse compiled Rust crates across worktrees, machines, and CI, but they sit at different layers.** mr boxington wraps the compiler under the `cargo` you already run, so every Cargo command and feature keeps working. Struo replaces Cargo's planning with its own build graph, which lets it cache every step, run steps on remote machines, and build other languages in the same graph, at the cost of supporting a documented subset of Cargo. In a head-to-head ripgrep benchmark, mbx was faster for a single cold build and an unchanged second worktree, and Struo was faster for edits in a fresh worktree and for several builds running at once.

## What is mr boxington?

[mr boxington](https://mr-boxington.jdx.dev/) (command `mbx`) is an MIT-licensed build cache for Rust by jdx, at version 2.4.0 when this page was reviewed. Cargo plans the build as usual, and mbx sits in front of `rustc` as a `RUSTC_WRAPPER`. For each compiler call it derives a content-addressed key and restores the output when it has seen the same inputs before ([how it works](https://mr-boxington.jdx.dev/how-it-works)). It maps checkout, registry, and toolchain paths to placeholders, so worktrees at different paths share results.

Beyond compiles, mbx caches build-script runs, native links on hosts it can describe, and the C and C++ compiles that the `cc` and `cmake` crates run. It keeps private incremental state for crates you edit and prunes old `target/` directories within a disk budget. Builds that share a cache directory take compiler slots from one machine-wide pool, and a build that needs a dependency compile another build is already running waits for that result instead of repeating it. When the local pool is full, mbx can send library compiles over SSH to your own Linux machines ([build servers](https://github.com/jdx/mr-boxington/blob/main/docs/build-servers.md)). In CI, mbx reads and writes a remote cache on its own cache server, an S3-compatible bucket, an OCI registry, or the GitHub Actions cache, and by default only pushes to protected branches publish ([remote cache](https://mr-boxington.jdx.dev/remote-cache)).

When mbx cannot model a compiler call exactly, it runs the compiler without caching and records the reason as a bypass, which `mbx explain` reports ([caching limits](https://mr-boxington.jdx.dev/limits)).

## What is Struo?

Struo is an open-source, MIT-licensed language and automation engine from [Tuist](https://tuist.dev). In a Cargo workspace it reads `Cargo.toml` and `Cargo.lock` with no configuration, resolves dependencies inside its build graph, and runs `rustc` itself, so each workspace crate and each locked dependency is a separately cached action ([Rust and Cargo guide](/docs/guide/graph/rust)). It keys each action on its full command and compiles with the checkout recorded as `.`, so clones at different paths share results without rewriting paths.

The same graph covers other ecosystems, such as Swift packages, Xcode, Go, Zig, and C, plus annotated scripts ([ecosystems](/docs/guide/graph/ecosystems)). Results can be shared through an HTTP cache, S3 or Azure storage, any Bazel Remote Execution API cache, or Tuist, and actions can run on remote machines ([infrastructure](/docs/guide/infrastructure/)).

## How they differ

| | mr boxington | Struo |
| --- | --- | --- |
| Who plans the build | Cargo. mbx wraps each `rustc`, `rustdoc`, and build-script C or C++ compiler call. | Struo, from Cargo's manifests and lockfile. Cargo does not run. |
| Commands | Any Cargo command, including `check`, `clippy`, `doc`, and `run`. | `struo build`, `struo test`, and `struo run`. Behind the `cargo` command, Struo handles the default debug `build` and `test` and passes every other command to Cargo. |
| What gets cached | Each compiler call it can model, build-script runs, and native links on described hosts. | Every action Struo runs: compiles, build-script runs, links, and test runs. |
| Inputs it cannot model | Runs uncached and reports a bypass. | Struo writes each command itself. Some unsupported Cargo features stop the build with an error; others, such as the `lto` and `panic` profile settings, are not applied. |
| Second worktree | Shares results through path placeholders, and can seed a new checkout from units another checkout built. | Shares results through path-independent keys. |
| Local edit loop | Learned incremental state per checkout, on by default outside CI. | Opt-in managed incremental state, Linux only. |
| Builds running side by side | One machine-wide pool of compiler slots. Identical compiles of crates outside the workspace run once. | Each build budgets CPU and memory on its own. Identical actions run once across checkouts that share a cache, workspace crates included. |
| Restoring outputs | Reflink, then a read-only hard link into one target directory at a time, then a copy. | Writes a new copy of each restored file. |
| Shared cache | mbx cache server, S3, OCI registry, GitHub Actions cache. | HTTP cache, S3 or Azure storage, Bazel Remote Execution API caches, Tuist. |
| Running work elsewhere | Build servers: library compiles that would wait for a local slot can run over SSH on your own Linux machines. | Remote execution of any action on Tuist workers or Remote Execution API services. |
| Other languages | C and C++ that build scripts compile, or commands run with `mbx exec`. | Swift, Xcode, Go, Zig, C, CMake, Gradle, and scripts in one graph. |

## What the numbers say

**In one ripgrep benchmark on a 16-CPU Linux machine, mbx 2.4.0 won the single-build scenarios with nothing to reuse or nothing changed, and Struo won the edit and concurrency scenarios.** Each figure is a median of five rounds, and every build produced the same `rg` output ([run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees/runs/2026-12-20-in-flight-dedup-mbx-v2.4.0)):

| Scenario | Cargo | mr boxington | Struo |
| --- | --- | --- | --- |
| Cold build, empty cache | **3.46 s** | 3.58 s | 4.03 s |
| Second worktree, same commit | 3.43 s | **0.16 s** | 0.19 s |
| Second worktree, one edit to `main.rs` | 3.41 s | 1.14 s | **0.99 s** |
| Five worktrees at once, empty cache | 6.94 s, 91 s of CPU | 5.28 s, 46 s of CPU | **4.01 s, 20 s of CPU** |
| Five worktrees at once, each with its own edit | 6.96 s | 1.94 s | **1.57 s** |

Struo's lead with five cold builds comes from running each identical action once across the five checkouts, workspace crates included, while mbx deduplicates only crates outside the workspace. mbx used less peak memory in the edit scenarios: 1.9 GB against Struo's 2.5 GB with five edits at once. ripgrep is a small workspace that builds in about 3.5 s, so larger workspaces can rank the tools differently.

### How we measure

The benchmark harness is a single script in the Struo repository, [`run.py`](https://github.com/tuist/struo/blob/main/benchmarks/head-start/ripgrep-worktrees/run.py), with its scenarios described in the [harness README](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees). Each round starts every tool from fresh checkouts at different paths and an empty cache, runs the tools in turn, records wall time, CPU time, and peak memory, and checks every binary's output. Each tool runs with its defaults: mbx keeps its incremental state for edited crates, and Struo runs without its opt-in incremental state. The run directory keeps every sample, the tool versions, and the command to repeat it.

The Struo build measured is a development build from December 20, ahead of the next release, because it includes the cross-checkout deduplication. A [repeat](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees/runs/2026-12-20-rebased-shared-results-mbx-v2.4.0) on later Struo source, on a host that ran slower, had the same winner in every scenario. The run was made by the Struo team; mbx's own [benchmarks](https://mr-boxington.jdx.dev/benchmarks) use other projects, such as hk, where a new worktree of the same commit took 1.8 s against 19.6 s for Cargo.

## Where mr boxington is ahead

- **Cargo compatibility.** Because Cargo still plans the build, mbx works with every Cargo feature and command. Struo reads only the `dev`, `test`, and `release` profiles, does not apply `lto` or `panic` settings, and rejects `[replace]`, artifact dependencies, and some Cargo configuration overrides ([dependencies](/docs/guide/graph/rust#manage-dependencies), [profiles](/docs/guide/graph/rust#profiles-and-native-build-parallelism)).
- **Single builds with nothing new to compile.** In the run above, mbx restored an unchanged second worktree in 0.16 s against Struo's 0.19 s, and finished a cold build in 3.58 s against 4.03 s.
- **Local edits by default.** mbx keeps incremental state for edited crates without configuration, and its own benchmark puts its edit loop level with Cargo's ([mbx benchmarks](https://mr-boxington.jdx.dev/benchmarks)). Struo needs `[local_execution_state]` turned on and Linux. With it, edits to a shared Helix library took 7.5 to 9.4% longer than Cargo's ([Helix run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/helix/runs/2026-12-19-269f7eb7-rattle-scheduling)).
- **One budget for the machine.** mbx's builds draw compiler slots from one pool, so builds running side by side never exceed the machine's CPU and memory budget together. Each Struo build budgets on its own, so the work it does not share can add up.
- **Cheaper restores.** mbx links a cached file into place where the filesystem allows it. Struo writes every restored byte again.
- **Explaining misses.** mbx gives a reason for every bypass in its build summary and in `mbx explain`. Struo does not yet say when, for example, an unrecognized `-Z` flag keeps a crate from using incremental state.

## Where Struo is ahead

- **Builds running at the same time.** Checkouts that share a cache run each identical action once, including workspace crates. In the run above, five cold builds at once finished in 4.01 s against mbx's 5.28 s, with less than half its CPU time.
- **Edits in a fresh worktree.** A new worktree with one edit rebuilt in 0.99 s against mbx's 1.14 s, and five such worktrees at once in 1.57 s against 1.94 s.
- **Remote execution.** Struo can send any action to Tuist workers or any Bazel Remote Execution API service. mbx's build servers take only library compiles, only when the local machine is full, and only on Linux machines you run.
- **Standard cache servers.** Struo reads and writes any Bazel Remote Execution API cache, such as bazel-remote, BuildBuddy, EngFlow, or NativeLink, so a team that already runs one can reuse it ([Remote Execution API provider](/docs/guide/infrastructure/reapi)).
- **One graph for more than Rust.** A repository that also builds Swift, Xcode, Go, Zig, or C, or runs scripts, gets the same caching, test selection with `struo query affected-tests`, and agent tools across all of it.
- **Every step is an action.** Struo has no category of compiles it leaves uncached: if it runs a step, it keys and stores it, though results built with incremental state stay on the machine that built them. Struo also compiles with the checkout recorded as `.`, while mbx notes that restored debug information can keep the original checkout's paths.

## Choose mr boxington when

You want to keep running `cargo` for everything, or your workspace relies on Cargo features Struo does not support. mbx needs no change to the repository, and it works with Cargo's own planning, check, Clippy, and documentation commands.

## Choose Struo when

Several builds often run at once on one machine, such as agents working in parallel worktrees, or you want remote execution, a cache that also covers other languages and scripts in the repository, or a standard Remote Execution API cache your team already runs. Struo needs no `struo.star` for a supported Cargo workspace; run `struo build` next to the root `Cargo.toml` ([getting started](/docs/guide/getting-started)).

## First experiment

Run the [benchmark harness](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees) as is, or point the same scenarios at your own workspace: a cold build, a second worktree of the same commit, a second worktree with an edit, and several worktrees building at once. Run both tools on the same machine, alternate them between rounds, and check that both produce a working binary.

## Frequently asked questions

### Does Struo replace mr boxington?

For the builds Struo runs, yes: Struo plans and caches the whole build, so no compiler wrapper is involved. For Cargo commands Struo does not handle, such as `cargo check` or `cargo clippy`, Struo hands the command to Cargo unchanged, so a compiler wrapper Cargo is configured with, such as mbx, still applies.

### Is mr boxington faster than Struo?

It depends on the scenario. On ripgrep, mbx was faster for a single cold build (3.58 s against 4.03 s) and an unchanged second worktree (0.16 s against 0.19 s). Struo was faster for a second worktree with an edit (0.99 s against 1.14 s) and for five worktrees building at once (4.01 s against 5.28 s from an empty cache). Run the harness above on your own workspace before deciding.

### Does mr boxington support remote execution?

Partly. mbx's build servers run library compiles over SSH on Linux machines you set up, when the building machine has no free slot. Binaries, tests, build scripts, and edited workspace crates still compile locally. Struo can run any action on Tuist workers or Remote Execution API services.

### Do I have to stop running cargo to use Struo?

No. With a mise wrapper, `cargo build` and `cargo test` run through Struo, and every other Cargo command runs Cargo unchanged ([keep Cargo commands](/docs/guide/graph/rust#keep-cargo-commands)).

### Can mr boxington and Struo share one cache?

No. Each uses its own keys and storage layout, so they do not read each other's results.

## Sources and review

Sources checked on **2026-12-20**. Written by the Struo team, not an independent benchmark. mr boxington facts come from its [repository](https://github.com/jdx/mr-boxington) and [release notes](https://github.com/jdx/mr-boxington/releases) (2.4.0 at review time) and its documentation on [how it works](https://mr-boxington.jdx.dev/how-it-works), [build servers](https://github.com/jdx/mr-boxington/blob/main/docs/build-servers.md), [caching limits](https://mr-boxington.jdx.dev/limits), [remote caching](https://mr-boxington.jdx.dev/remote-cache), and [benchmarks](https://mr-boxington.jdx.dev/benchmarks). Struo facts come from the linked documentation and from benchmark runs kept in the [Struo repository](https://github.com/tuist/struo/tree/main/benchmarks/head-start), each with its tool versions, machine, and commands.
