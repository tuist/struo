---
title: Try Forge code generation in Rust builds
date: 2026-12-14
---

Rust targets can opt into an installed Forge codegen backend with
`codegen_backend = "forge"`. Struo keeps ownership of dependency resolution,
scheduling, and action caching, while Forge generates machine code through
rustc. LLVM remains the default and still compiles build scripts and procedural
macros.

This experimental integration requires a plugin matching the selected compiler
and local execution. It does not enable Forge's whole-program LTO. Named Forge
builds honor the existing opt-in local incremental compiler state for eligible
workspace crates, with the same resource and cache restrictions as LLVM.
Per-package overrides let unsupported crates keep LLVM without switching the
whole project.

See [Rust backend selection](/docs/guide/graph/rust/incremental#choose-a-codegen-backend)
for setup and limitations.
