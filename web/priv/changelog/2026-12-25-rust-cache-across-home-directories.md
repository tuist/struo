---
title: Rust builds share results between home directories
date: 2026-12-25
---

Rust builds now reuse each other's cached results when the only difference is
the home directory. Until now the paths of `rustc`, of build script tools such
as `cmake`, and of the tools mise adds to `PATH` put your home directory into
every cache key, so a laptop never reused what CI had compiled. Commands still
see the real paths. The compiler's version and the digest of each build script
tool stay in the key, so a different toolchain never shares results.

Modules can do the same for their own tools with `portable_tool_path`.

Builds also run again when a file outside the workspace changes, if a build script
reports it with `rerun-if-changed`. Before, Struo ignored such a file and kept the
old result.

Rust targets, and commands that use tools from mise, run once more after
upgrading, because their cache keys changed.
