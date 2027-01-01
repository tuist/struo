%{
  title: "Struo vs Buck2 for Rust: BUCK files or your existing Cargo workspace",
  tool: "Buck2",
  description: "Buck2 is Meta's remote-execution-first build system, with Rust rules and reindeer to generate BUCK files for Cargo crates. Struo builds the Cargo workspace as it is. Where each is ahead, with numbers from one rust-analyzer run.",
  brings: "A remote-execution-first engine written in Rust, Starlark rules you own, and precise incremental rebuilds.",
  evaluate: "Whether you want to own BUCK files and rules for your Rust code, and how much remote execution you plan to use.",
  reviewed: "2026-12-20",
  order: 5
}
---

**Buck2 and Struo both build Rust crate by crate, cache each action, and can run actions remotely, but Buck2 builds from BUCK files and Starlark rules you own, while Struo builds a Cargo workspace from `Cargo.toml` as it is.** In a rust-analyzer run the two built from scratch in about the same time, and Struo restored a fresh checkout from a warm shared cache faster.

## What is Buck2?

[Buck2](https://buck2.build/docs/about/why/) is Meta's open-source build system, written in Rust and dual-licensed under MIT and Apache-2.0. Targets live in `BUCK` files, every rule is written in Starlark, and the engine computes the build as one incremental graph. Buck2 is remote execution first: local execution is a special case of remote execution, and it speaks the [Remote Execution API](https://buck2.build/docs/users/remote_execution/). Meta uses it internally with remote execution always on; its documentation notes that the open-source setup without remote execution may be less polished.

For Rust, Buck2's prelude provides Rust rules, and [reindeer](https://github.com/facebookincubator/reindeer) generates BUCK rules for third-party Cargo crates. First-party crates are declared in BUCK files.

## What is Struo?

Struo is an open-source, MIT-licensed language and automation engine from [Tuist](https://tuist.dev). In a Cargo workspace it reads `Cargo.toml` and `Cargo.lock` with no configuration, derives a target for every crate, and runs `rustc` itself ([Rust and Cargo guide](/docs/guide/graph/rust)). Teams that want an explicit graph can declare targets in `struo.star` or Starlark `struo.star` files and write their own target kinds in Starlark ([Starlark build files](/docs/guide/graph/starlark)).

Struo shares results through an HTTP cache, S3 or Azure storage, Tuist, or any Remote Execution API cache, and runs actions remotely on Tuist workers or Remote Execution API services ([infrastructure](/docs/guide/infrastructure/)).

## How they differ

| | Buck2 | Struo |
| --- | --- | --- |
| First-party crates | Declared in BUCK files | Derived from `Cargo.toml` |
| Third-party crates | Vendored and turned into BUCK rules by reindeer | Resolved in the build graph from `Cargo.lock` |
| Rules | Starlark prelude you can fork and extend | Starlark target kinds you can extend; Cargo, Swift, Xcode, Go, Zig, and other kinds built in |
| Remote execution | Remote Execution API, designed in from the start | Remote Execution API or Tuist workers |
| Shared cache | Remote Execution API cache | Remote Execution API cache, HTTP cache, object storage, Tuist |
| Cargo tooling | Separate from the Buck2 build | `cargo build` and `cargo test` can route through Struo; other commands stay with Cargo |

## What the numbers say

One run built the rust-analyzer binary (`dev` profile, rustc 1.100.1) on a 16-CPU Linux machine with Buck2 2026-07-14 (`1560aca2`) and reindeer against the published Struo 3.1.1. Buck2 used bazel-remote 2.6.2 and Struo used S3-compatible storage, both through a simulated same-region network (2 ms, 5 Gbit/s). Medians of five rounds ([cache run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-same-region), [edit run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-incremental)):

| Scenario | Buck2 | Struo |
| --- | --- | --- |
| Cold build, empty caches | **41.47 s** | 41.85 s |
| Fill the shared cache (one build) | 50.78 s, 753.2 MB uploaded | **46.17 s, 383.1 MB uploaded** |
| Fresh checkout, warm shared cache | 3.14 s, 85 MB downloaded | **1.18 s, 76 MB downloaded** |
| Fresh checkout, warm shared cache, one edit | 14.36 s | **9.35 s** |
| Edit to the binary's own crate | **6.33 s** | 6.75 s; 3.23 s with incremental state |

Read these with the setup in mind. rust-analyzer has no Buck2 build, so the benchmark generated BUCK files for its workspace crates and used reindeer for the rest. Buck2 uploads nothing from its Rust rules unless `buck2.default_allow_cache_upload` is on, so the cache runs turned it on. Edits to a crate most others depend on were not measured for Buck2, to stay within the machine's disk. Every build's binary was run afterwards and produced identical output.

## Where Buck2 is ahead

- **Remote execution at scale.** Buck2 was built for remote execution from the start and runs Meta's monorepo builds that way.
- **Precise incremental engine.** Buck2 computes the whole build as one graph, which its documentation says lets it track changes very precisely and run phases in parallel. Without incremental state, its edit to the binary's own crate was slightly faster than Struo's.
- **Rules you own.** All of Buck2's rules, including Rust's, are Starlark in a prelude you can change.

## Where Struo is ahead

- **No BUCK files for Cargo workspaces.** Struo builds the workspace from `Cargo.toml`, so adding a crate or dependency needs no generated build file or vendoring step.
- **Restores and seeding.** In the run above, Struo restored a fresh checkout in 1.18 s against 3.14 s, and uploaded about half as much to fill the cache.
- **Local edits with incremental state.** With incremental state on, Struo's edit to the binary's own crate took 3.23 s against Buck2's 6.33 s.

## Choose Buck2 when

You run a large multi-language monorepo, want to own every rule, and plan to build with remote execution most of the time.

## Choose Struo when

You want shared caching and remote execution for Cargo workspaces and other existing projects without writing BUCK files, and want to adopt it one project at a time.

## First experiment

Take one Cargo workspace and a Remote Execution API cache. Time a cold build, a build on a second machine with the warm cache, and a one-line edit with each tool, and count the work needed to generate and keep BUCK files up to date as dependencies change.

## Frequently asked questions

### Does Buck2 build Cargo projects directly?

Not from `Cargo.toml` alone. Buck2 builds Rust from BUCK files; reindeer generates them for third-party crates, and first-party crates need their own BUCK targets.

### Can Struo and Buck2 share a remote cache server?

They can use the same Remote Execution API server, such as bazel-remote. Each tool keys its own actions, so they do not reuse each other's results.

### Is Struo faster than Buck2?

From scratch they were within half a second on rust-analyzer. Struo restored a fresh checkout from a warm cache in 1.18 s against 3.14 s. Buck2 was slightly faster on a local edit unless Struo's incremental state was turned on. Measure on your own project.

## Sources and review

Sources checked on **2026-12-20**. Written by the Struo team, not an independent benchmark. Buck2 facts come from [Why Buck2](https://buck2.build/docs/about/why/), its [remote execution documentation](https://buck2.build/docs/users/remote_execution/), and the [reindeer repository](https://github.com/facebookincubator/reindeer). Numbers come from rust-analyzer runs kept in the [Struo repository](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer), with the generated Buck2 files and every tool version recorded there. Struo has changed since 3.1.1, so rerun before relying on an exact figure.
