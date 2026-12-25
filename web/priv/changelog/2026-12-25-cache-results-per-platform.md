---
title: Cached results stay on their platform
date: 2026-12-25
---

A command's cached result is now reused only by computers with the same operating system
and architecture. Before, two computers that shared a cache could get each other's result
when the command, its files and its environment were the same. For example, a `genrule` or
a script that runs `uname -m` could return `x86_64` on an arm64 computer.

You don't need to change anything. Commands that run on your own computer run once more
after you upgrade. Results from remote execution, and downloads, stay cached.
