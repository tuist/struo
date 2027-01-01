%{
  title: "Struo vs sccache: shared caching for Rust builds",
  tool: "sccache",
  description: "sccache caches rustc and C/C++ compiler calls under Cargo and many other build tools, with a long list of storage backends. Struo caches every step of a Rust build, including links and incremental crates. Where each is faster.",
  brings: "A mature compiler cache for Rust, C, C++, and CUDA, with many storage backends and distributed compilation.",
  evaluate: "How much of your build sccache can cache (binaries, proc macros, incremental crates), and whether one cache should cover the whole build.",
  reviewed: "2026-12-20",
  order: 3
}
---

**sccache caches individual compiler calls for Cargo and other build tools; Struo caches every step of a Rust build, including the links and incremental crates sccache skips by default.** In a rust-analyzer benchmark, sccache built faster from scratch and uploaded less to seed its cache, while Struo restored a fresh checkout from a warm shared cache in 1.18 s against 5.45 s.

## What is sccache?

[sccache](https://github.com/mozilla/sccache) is an Apache-2.0 compiler cache from Mozilla. It wraps compiler calls, through Cargo's `RUSTC_WRAPPER` for Rust or as a launcher for C and C++ build tools, and returns a cached result when the inputs match. It supports `rustc`, GCC, Clang, MSVC, NVCC, and other compilers, and stores results on local disk or in S3, R2, Redis, Memcached, Google Cloud Storage, Azure, the GitHub Actions cache, WebDAV, and other backends. It also offers distributed compilation, which sends compiles to build servers.

sccache's [Rust caveats](https://github.com/mozilla/sccache/blob/main/docs/Rust.md) set the boundaries. Crates that invoke the linker, such as binaries, `dylib`, `cdylib`, and `proc-macro` crates, are not cached, though procedural macros can be opted in with `SCCACHE_CACHE_PROC_MACROS=1`. Incrementally compiled crates, which Cargo's `dev` profile uses for workspace members, are not cached by default; `SCCACHE_ALLOW_INCREMENTAL=cache` caches them. Cache hits need matching absolute paths unless `SCCACHE_BASEDIRS` strips the checkout from keys.

## What is Struo?

Struo is an open-source, MIT-licensed language and automation engine from [Tuist](https://tuist.dev). In a Cargo workspace it reads `Cargo.toml` and `Cargo.lock` with no configuration and runs `rustc` itself, so each crate's compile, each build-script run, each link, and each test run is a cached action ([Rust and Cargo guide](/docs/guide/graph/rust)). Keys do not depend on the checkout path, so clones at different paths share results without extra settings.

Results can be shared through an HTTP cache, S3 or Azure storage, any Bazel Remote Execution API cache, or Tuist, and actions can run on remote machines ([infrastructure](/docs/guide/infrastructure/)).

## How they differ

| | sccache | Struo |
| --- | --- | --- |
| How it plugs in | Compiler wrapper under Cargo, CMake, and other build tools | Engine that reads Cargo's manifests and runs `rustc` |
| Rust binaries and links | Not cached | Cached |
| Procedural macros | Opt-in | Cached |
| Incremental workspace crates | Not cached by default; `SCCACHE_ALLOW_INCREMENTAL=cache` caches them | Cached when built without incremental state; with it, kept on the machine that built them |
| Checkout paths | Must match unless `SCCACHE_BASEDIRS` is set | Do not enter keys |
| Storage | Local disk, S3, R2, Redis, Memcached, GCS, Azure, GitHub Actions, WebDAV, and more | Local, HTTP cache, S3 or Azure storage, Bazel Remote Execution API caches, Tuist |
| Running work elsewhere | Distributed compilation of compiler calls | Remote execution of any action |
| Languages | Rust, C, C++, CUDA, HIP, assembler | Rust, Swift, Xcode, Go, Zig, C, and scripts in one graph |

## What the numbers say

One run built the rust-analyzer binary (`dev` profile, rustc 1.100.1) on a 16-CPU Linux machine with sccache 0.21.0 and the published Struo 3.1.1. sccache used Redis and ran with `CARGO_INCREMENTAL=0`, which it needs to cache workspace crates; Struo used S3-compatible storage. Remote rows went through a simulated same-region network (2 ms, 5 Gbit/s). Medians of five rounds ([cache run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-same-region), [edit run](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer/runs/2026-12-12-v3.1.1-incremental)):

| Scenario | sccache | Struo |
| --- | --- | --- |
| Cold build, empty caches | **34.02 s** | 41.85 s |
| Fill the shared cache (one build) | **34.10 s, 223.5 MB uploaded** | 46.17 s, 383.1 MB uploaded |
| Fresh checkout, warm shared cache | 5.45 s, 223 MB downloaded | **1.18 s, 76 MB downloaded** |
| Fresh checkout, warm shared cache, one edit | 10.42 s | **9.35 s** |
| Edit to the binary's own crate | 6.34 s | 6.75 s; **3.23 s** with incremental state |
| Edit to a crate most others use | 28.12 s | 27.59 s; **10.69 s** with incremental state |

Plain Cargo took 36.97 s cold and 2.42 s and 8.62 s for the two edits. Every build's binary was run afterwards and produced identical output.

## Where sccache is ahead

- **Cold builds and seeding.** sccache's cold rust-analyzer build took 19% less time than Struo's, and it uploaded 42% less to fill its cache.
- **Breadth.** sccache works under almost any build tool, caches C, C++, and CUDA compiles, and supports more storage backends.
- **No change to how you build.** Set `RUSTC_WRAPPER` and keep every Cargo command and feature. Struo supports a documented subset of Cargo ([dependencies](/docs/guide/graph/rust#manage-dependencies), [profiles](/docs/guide/graph/rust#profiles-and-native-build-parallelism)).
- **Maturity.** sccache has been developed in the open since 2016.

## Where Struo is ahead

- **Restoring a whole build.** Struo caches links and binaries, so a fresh checkout with a warm cache restored rust-analyzer in 1.18 s, against 5.45 s for sccache.
- **Local edits.** With incremental state turned on, Struo's edits took half as long as sccache's or less in the run above. sccache ran with incremental compilation off, which it needs to cache workspace crates.
- **Paths and configuration.** Struo needs no wrapper variables, path settings, or incremental settings to share across checkouts.
- **Remote execution and other languages.** Struo can run any action on remote machines and build other ecosystems in the same graph.

## Choose sccache when

You want a cache that works under the build tools you already use, including CMake for C and C++, or you need a storage backend Struo does not offer. sccache is also the smaller change: one environment variable.

## Choose Struo when

You want the whole Rust build cached, including binaries and incremental workspace crates, so fresh checkouts, CI runners, and agents restore it in seconds. Struo also fits repositories that build several languages and want one cache and one test-selection model.

## First experiment

On one workspace, time a cold build, a build on a fresh checkout after another machine has filled the shared cache, and that same fresh build after a one-line edit. Use the same storage for both tools where you can, and check the size each one uploads and downloads.

## Frequently asked questions

### Can sccache cache Rust binaries?

No. sccache's documentation says crates that invoke the system linker, such as `bin`, `dylib`, `cdylib`, and `proc-macro` crates, cannot be cached; procedural macros can be opted in with `SCCACHE_CACHE_PROC_MACROS=1`. Struo caches links like any other action.

### Does sccache work with incremental compilation?

By default sccache exits with an error when `CARGO_INCREMENTAL=1` is set. `SCCACHE_ALLOW_INCREMENTAL=1` lets the build run with incremental crates uncached, and `SCCACHE_ALLOW_INCREMENTAL=cache` caches them too.

### Can I use sccache and Struo together?

Not for the same Rust build: Struo runs `rustc` itself rather than through Cargo's wrapper. sccache can keep caching C and C++ builds elsewhere in the repository.

### Is Struo faster than sccache?

From scratch, no: sccache built rust-analyzer in 34.02 s against Struo's 41.85 s. With a warm shared cache, Struo restored a fresh checkout in 1.18 s against 5.45 s, and with incremental state its edits took half as long or less.

## Sources and review

Sources checked on **2026-12-20**. Written by the Struo team, not an independent benchmark. sccache facts come from its [README](https://github.com/mozilla/sccache) and [Rust documentation](https://github.com/mozilla/sccache/blob/main/docs/Rust.md). Numbers come from rust-analyzer runs kept in the [Struo repository](https://github.com/tuist/struo/tree/main/benchmarks/head-start/rust-analyzer), with sccache 0.21.0, Struo 3.1.1, and the tool versions, machine, and commands recorded there. Struo has changed since 3.1.1, so rerun before relying on an exact figure.
