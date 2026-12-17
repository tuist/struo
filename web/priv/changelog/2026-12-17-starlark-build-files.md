---
title: Declare a whole build in Starlark with struo.star
date: 2026-12-17
---

A package can now declare its targets in a Starlark `struo.star` instead of
`struo.toml`, and the root `struo.star` can hold workspace settings, so a
workspace needs no TOML at all. Target kinds are callable functions, `load()`
shares macros between packages, and loading a file that defines target kinds
makes them available without a `[modules]` table.

Rust binaries and tests that Struo builds from unchanged Bazel files now link
the C libraries their Rust dependencies use.
