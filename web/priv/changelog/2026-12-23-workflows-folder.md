---
title: List a repository's workflows
date: 2026-12-23
---

`struo query workflows` lists the triggers and loops a repository offers, with
their inputs and the command that starts each one. It reads only the root manifest
and `workflows/`, so it's quick in a large repository and doesn't run your build
tools. `--at` reads them from any commit, even in a bare repository, and `--event`
says which ones an event starts. Coding agents can use the
[`struo_query_workflows`](/reference/mcp/tools) tool.

Struo now has a recommended place for loops: `workflows/struo.star`. Struo loads
it even when `[workspace] include` in your root manifest names only other
packages. Before, such a list silently hid the loops in it. If you don't want
that file loaded, add `workflows` to `exclude`.

The loop starter now creates `workflows/` instead of `loops/`. Loops in other
folders keep working. If you move one, its name changes, for example from
`loops/fix-issue` to `workflows/fix-issue`, and a run in progress doesn't follow
it, so finish that run first.

`struo run` on a loop now reads that loop's own manifest first, so it no longer
searches the whole repository to find it.

A [trigger](/guide/infrastructure/triggers) that runs a loop now fails. Before, it
reported that it passed, but the loop never started.
