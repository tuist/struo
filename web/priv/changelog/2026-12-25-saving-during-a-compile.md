---
title: Fix wrong cached results after saving during a Rust compile
date: 2026-12-25
---

If you saved a Rust source while Struo was compiling that crate, Struo could store the
old program as the result of the new source. Later builds then returned the old program,
and so did other computers that share the cache. Struo now leaves such a result out of
the cache and compiles the crate again on the next build.

Struo also ignores the Rust results it stored before this update, because some could be
wrong. The first build after the update compiles your Rust crates again.
