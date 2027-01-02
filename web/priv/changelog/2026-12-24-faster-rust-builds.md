---
title: Rust builds wait less on dependencies
date: 2026-12-24
---

A Rust target that sets `cargo_package` and takes its crates from
`cargo_dependencies` now waits only for the crates its own package lists.
Before, it waited for every crate in the workspace, and building one library
compiled them all. Only `rust_test` targets wait for development dependencies.
Manifests stay the same.

On Linux and macOS, these targets also start compiling as soon as the metadata of
their crates is ready, instead of after the slowest crate finishes generating
code. Path dependencies outside the workspace release their metadata early too,
and so do crates with a build script.

Procedural macros and other crates that only run during the build no longer take
the optimization level, codegen units, or link-time optimization from
`dep_rustc_flags`, as with Cargo's default `build-override`.

`struo test` also resolves independent parts of a project's graph together
instead of one at a time. After upgrading, projects that set those flags rebuild
their build-time crates once, and path dependencies outside the workspace
rebuild once on Linux and macOS.

Target kind authors can do the same for their own dependency sets: a resolver may
return [`dependents`](/reference/modules/resolvers#give-each-dependent-its-own-target).
