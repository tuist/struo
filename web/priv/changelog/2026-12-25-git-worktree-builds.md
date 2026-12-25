---
title: Reuse Rust builds across Git worktrees
date: 2026-12-25
---

A new Git worktree at the same commit now reuses the crates another checkout
built, even when a build script reads the commit. Before, every crate that depended
on such a script compiled again.

Build scripts that put the commit in a version string also run again after each new
commit. Before, the binary could keep showing an older one.

This release also fixes builds that could use an older copy of a file when one
action wrote it into a directory another action had made.
