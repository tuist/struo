%{
  title: "Struo vs Cargo: building Rust workspaces with a shared cache",
  tool: "Cargo",
  description: "Struo builds Cargo workspaces from Cargo.toml without running Cargo, so each crate is cached across worktrees, machines, and CI. Cargo is still faster for cold builds and local edits, and supports every Cargo feature.",
  brings: "Rust's official build tool and package manager, with full feature coverage and the fastest local edit loop.",
  evaluate: "How often you rebuild the same commit on another checkout or machine, against the Cargo features and edit speed you rely on.",
  reviewed: "2026-12-20",
  order: 2
}
---

**Struo reads the same `Cargo.toml` and `Cargo.lock` that Cargo does, but plans and runs the build itself, so it can store each crate it compiles and reuse it in another checkout, on another machine, or in CI.** Cargo keeps build results in each checkout's `target/` directory. Choose Struo when the same commits are built in many places; keep Cargo when the fastest single-machine edit loop or full Cargo compatibility matters more.

## What is Cargo?

[Cargo](https://doc.rust-lang.org/cargo/) is Rust's build tool and package manager. It resolves dependencies, plans the build, and runs `rustc` for each crate. Build results live in the checkout's `target/` directory. In the `dev` profile, Cargo compiles workspace members and path dependencies incrementally, so an edit recompiles only what changed ([profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)).

Cargo has no cache shared across checkouts or machines. Work on one is in progress: Cargo's tracking issue for a [per-user artifact cache](https://github.com/rust-lang/cargo/issues/5931) is open, and a December 2026 change adds `-Zshared-object-storage` to nightly Cargo, which deduplicates build files across workspaces without yet reusing builds. Tools such as sccache and mr boxington add a cache by wrapping `rustc` through Cargo's [`build.rustc-wrapper`](https://doc.rust-lang.org/cargo/reference/config.html#buildrustc-wrapper) setting.

## What is Struo?

Struo is an open-source, MIT-licensed language and automation engine from [Tuist](https://tuist.dev). Run `struo build` next to a root `Cargo.toml` and Struo reads the workspace with no configuration, resolves registry and Git dependencies inside its build graph without running Cargo's resolver, and compiles each crate with `rustc`. Each workspace crate and each locked dependency is a separately cached action, keyed so that clones at different paths share results ([Rust and Cargo guide](/docs/guide/graph/rust)). [Building Cargo workspaces without Cargo](/blog/cargo-workspaces-without-cargo) explains the design.

Results can be shared through an HTTP cache, S3 or Azure storage, any Bazel Remote Execution API cache, or Tuist, and actions can run on remote machines ([infrastructure](/docs/guide/infrastructure/)).

## How they differ

| | Cargo | Struo |
| --- | --- | --- |
| Reads | `Cargo.toml`, `Cargo.lock`, Cargo configuration | The same files. Struo never edits them; a separate target proposes lockfile updates. |
| Where results live | The checkout's `target/` directory | A content-addressed cache on the machine, optionally shared with other machines |
| Second checkout of the same commit | Builds from scratch | Restores unchanged crates |
| Local edits | Incremental by default | Opt-in managed incremental state, Linux only |
| Profiles | All, including custom profiles, `lto`, and `panic` | `dev`, `test`, and `release`; no `lto` or `panic` settings |
| Commands | Every Cargo command | `build`, `test`, and `run`; other commands stay with Cargo |
| Test selection | Runs the tests you name | `struo query affected-tests` selects tests a change can reach |
| Remote execution | No | Yes, on Tuist workers or Remote Execution API services |

## What the numbers say

All runs below build each project's `dev` profile on Linux, with both tools on the same machine. The rust-analyzer and ripgrep rows used the published Struo 3.1.1 on 16 CPUs, except the rows with five checkouts, which used a development build of Struo from December 20; the Helix rows used a development build on 8 CPUs.

| Scenario | Project | Cargo | Struo |
| --- | --- | --- | --- |
| Cold build | [Helix](https://github.com/tuist/struo/tree/main/benchmarks/head-start/helix/runs/2026-12-19-269f7eb7-rattle-scheduling) | **20.74 s** | 21.56 s |
| Cold build | [rust-analyzer](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-same-region) | **36.97 s** (31.00 s without incremental) | 41.85 s |
| Edit to a library most crates use | Helix | **2.63 s** | 2.87 s with incremental state |
| Edit to the binary's own crate | [rust-analyzer](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-incremental) | **2.42 s** | 3.23 s with incremental state, 6.75 s without |
| Second checkout of the same commit | [ripgrep](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees/runs/2026-12-12-v3.1.1-subrosa-v0.2.0) | 3.58 s | **0.27 s** |
| Second checkout of the same commit | rust-analyzer | 36.96 s | **13.27 s** |
| Five checkouts building at once, empty cache | [ripgrep](https://github.com/tuist/struo/tree/main/benchmarks/head-start/ripgrep-worktrees/runs/2026-12-20-in-flight-dedup-mbx-v2.4.0) | 6.94 s, 91 s of CPU | **4.01 s, 20 s of CPU** |
| Five checkouts at once, each with its own edit | ripgrep | 6.96 s | **1.57 s** |
| Fresh machine, warm shared cache | rust-analyzer | 36.97 s (no shared cache) | **1.18 s** |
| Fresh machine, warm shared cache, one edit | rust-analyzer | 37.11 s | **9.35 s** |

Each figure is a median of four to eight rounds. In the rust-analyzer second checkout, Struo compiled 11 crates again because one crate embeds its absolute checkout path through `env!("CARGO_MANIFEST_DIR")`. The shared-cache rows went through a simulated same-region network (2 ms, 5 Gbit/s). Every build's binary was run afterwards and checked for identical output.

## Where Cargo is ahead

- **Speed on one machine.** Cargo's cold builds ran 4 to 13% faster than Struo's, and its local edits 7.5 to 12% faster on Helix, in the runs above.
- **Feature coverage.** Cargo supports every profile setting, `[replace]`, artifact dependencies, every configuration file and override, and cross-target test runners. The Rust guide covers which [dependency declarations](/docs/guide/graph/rust#manage-dependencies) and [profile settings](/docs/guide/graph/rust#profiles-and-native-build-parallelism) Struo reads.
- **Ecosystem.** Every Rust tool, IDE, and CI integration assumes Cargo. Struo leaves `cargo check`, `cargo clippy`, `cargo doc`, and other commands to Cargo.

## Where Struo is ahead

- **Reusing work across checkouts.** A second worktree, an agent's sandbox, or a CI runner restores every unchanged crate instead of compiling it again.
- **Sharing work across machines.** With a shared cache, a fresh machine restores what CI or a teammate already built. Cargo would need a wrapper such as sccache or mr boxington, or a copied `target/` directory.
- **Remote execution and other languages.** Struo can run actions on remote machines and build Swift, Xcode, Go, Zig, C, and scripts in the same graph.

## Keep Cargo commands while using Struo

A mise wrapper puts Struo behind the `cargo` command. `cargo build` and `cargo test` then run through Struo, and every other request, including `--release`, `cargo check`, and `cargo clippy`, runs Cargo with its original arguments ([keep Cargo commands](/docs/guide/graph/rust#keep-cargo-commands)). Nobody on the team has to change how they type commands, and the workspace keeps building with Cargo alone.

## First experiment

Clone your workspace twice. Time a cold `cargo build` and a cold `struo build` in the first clone, then both again in the second clone, then a one-line edit to a library most crates depend on. Alternate the tools between rounds, and confirm both produce a working binary. Then [configure a shared cache](/docs/guide/infrastructure/) and build the same commit on a second machine.

## Frequently asked questions

### Does Struo replace Cargo?

Struo replaces Cargo's build planning for the builds it runs, and reads Cargo's own manifests to do it. `Cargo.toml` stays the source of truth, and Cargo still handles commands Struo does not, such as `cargo check`, `cargo clippy`, and `cargo publish`.

### Does Struo need a struo.star for a Cargo workspace?

No. Run `struo build`, `struo test`, or `struo query targets` next to the root `Cargo.toml`. Add a `struo.star` only to select features or a target platform, configure a shared cache, or declare targets Cargo does not describe.

### Is Struo faster than Cargo?

Not on a single machine building from scratch, where Cargo was 4 to 13% faster in the runs above. Struo is faster when the work was already done somewhere else: 0.27 s against 3.58 s for a second ripgrep checkout, and 1.18 s against about 37 s for rust-analyzer on a fresh machine with a warm shared cache.

### Does Struo support release builds?

Yes. `struo build --config token=release cargo` builds with Cargo's `release` profile and keeps release outputs separate from development outputs. Custom profiles and `lto` settings are not applied yet.

### Can Cargo share build results between machines?

Not by itself. Cargo keeps results in each checkout's `target/` directory, and a cross-workspace cache is still being designed. Compiler wrappers such as sccache or mr boxington, or a automation engine such as Struo, add that.

## Sources and review

Sources checked on **2026-12-20**. Written by the Struo team, not an independent benchmark. Cargo facts come from [The Cargo Book](https://doc.rust-lang.org/cargo/) and Cargo issue [#5931](https://github.com/rust-lang/cargo/issues/5931). Numbers come from benchmark runs kept in the [Struo repository](https://github.com/tuist/struo/tree/main/benchmarks/head-start), each with its tool versions, machine, commands, and correctness checks; the rust-analyzer runs used Cargo 1.100.1 and the published Struo 3.1.1. Struo has changed since 3.1.1, so rerun before relying on an exact figure.
