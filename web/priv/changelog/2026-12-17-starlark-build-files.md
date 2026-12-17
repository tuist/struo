---
title: Declare a whole build in Starlark with struo.star
date: 2026-12-17
---

A package can now declare its targets in a Starlark `struo.star` instead of
`struo.toml`, and the root `struo.star` can hold workspace settings, so a
workspace needs no TOML at all. Target kinds are callable functions, `load()`
shares macros between packages, and loading a file that defines target kinds
makes them available without a `[modules]` table.

Agents can start a Starlark workspace from any built-in starter:
`struo edit materialize-example` and `struo query example` take `--starlark`,
and the matching MCP tools take `starlark: true`, to write the starter's
manifests as `struo.star`. `struo edit apply`, `struo edit toolchain`,
`struo edit triggers`, `struo connect`, and the MCP edit tools now edit
`struo.star` too, rewriting only the arguments that change. `glob()` accepts
`exclude`.

Rust binaries and tests that Struo builds from unchanged Bazel files now link
the C libraries their Rust dependencies use.
