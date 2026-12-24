---
title: Rust builds wait less on dependencies
date: 2026-12-24
---

On Linux and macOS, a Rust target that takes its crates from
`cargo_dependencies` now starts compiling as soon as their metadata is ready,
instead of after the slowest crate finishes generating code. Path dependencies
outside the workspace release their metadata early too.

Procedural macros and other crates that only run during the build no longer take
the optimization level, codegen units, or link-time optimization from
`dep_rustc_flags`, as with Cargo's default `build-override`. A clean release
build of Struo went from 461 to 379 seconds and produced the same bytes.

`struo test` also resolves independent parts of a project's graph together
instead of one at a time. After upgrading, projects that set those flags rebuild
their build-time crates once, and path dependencies outside the workspace
rebuild once on Linux and macOS.
