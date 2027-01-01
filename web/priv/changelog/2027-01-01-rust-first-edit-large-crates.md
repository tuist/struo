---
title: Faster first edits in large Rust crates on Linux
date: 2027-01-01
---

After a build, Struo on Linux prepares the compiler in the background for
your first edit. It stopped after one minute, which was too short for a
crate that takes longer than that to compile, so the first edit compiled it
in full. Struo now takes up to ten minutes. It still pauses while other
programs need the processor and stops when you build again. Checkouts
that share a local cache take turns. An edit made before it finishes a crate
still compiles that crate in full.
