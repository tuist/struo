---
title: Keep loops in a workflows folder
date: 2026-12-23
---

Struo now has a recommended place for loops: `workflows/struo.star`. Struo loads
it even when `[workspace] include` in your root manifest names only other
packages. Before, such a list silently hid the loops in it. If you don't want
that file loaded, add `workflows` to `exclude`.

The loop starter now creates `workflows/` instead of `loops/`. Loops in other
folders keep working. If you move one, its name changes, for example from
`loops/fix-issue` to `workflows/fix-issue`, and a run in progress doesn't follow
it, so finish that run first.

A [trigger](/guide/infrastructure/triggers) that runs a loop now fails. Before, it
reported that it passed, but the loop never started.
