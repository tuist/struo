---
title: System dependencies are now part of your build graph
date: 2026-12-15
---

Your Struo build graph already includes your project targets and their external
package dependencies. Now you can add the system tools and libraries those
targets need to build.

For example, declare a versioned library in `struo.toml`:

```toml
[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
```

If only one crate in a Cargo workspace needs the library in `build.rs`, give
that crate access to `musl`. Other crates can build without waiting for the
download. Starlark targets, annotated scripts, and Xcode shell phases can use
the same dependency. Run `struo query schema system_dependency` to see which
packages you can declare by name.

On x86_64 Linux, you can also [build a Cargo workspace without installing Rust](/docs/guide/graph/system-dependencies#build-without-installing-rust).
Struo prepares Rust 1.82.0, Cargo and the linker for local builds. The toolchain
applies to the workspace, while each crate chooses its own build script inputs.

Struo caches each system dependency separately, so changing your build script
doesn't mean fetching the library again. Struo can restore pinned, relocatable
packages from Nixpkgs without Nix or Mise on your machine. If a package needs
compilation, Struo can schedule it and its missing prerequisites on a Linux
worker with Nix and cache each result.

Read the [system dependencies guide](/docs/guide/graph/system-dependencies)
for Cargo, Xcode, Starlark, and shell script examples.
