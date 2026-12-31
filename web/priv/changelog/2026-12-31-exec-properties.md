---
title: Run Linux and macOS steps in one build
date: 2026-12-31
---

A target can now [choose the machine it runs on](/guide/infrastructure/remote-execution#choose-a-machine-for-each-target)
with `exec_properties`. With a Tuist or REAPI provider, one `struo build --remote`
can run a command on a Mac, another on Linux, and pass files between them.
Previously, every step of a build ran on the same operating system.

If a rule of yours has its own `exec_properties` setting, pass it as
`attrs = {"exec_properties": ...}`.
