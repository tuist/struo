---
title: List a repository's workflows
date: 2026-12-23
---

`struo query workflows` lists the triggers and loops a repository offers, with
their inputs and the command that starts each one. It reads only `struo.star`
and the files it loads, so it's quick in a large repository and doesn't run your
build tools. `--at` reads them from any commit, even in a bare repository, and `--event`
says which ones an event starts. Coding agents can use the
[`struo_query_workflows`](/reference/mcp/tools) tool.

A [trigger](/guide/infrastructure/triggers) that runs a loop now fails. Before, it
reported that it passed, but the loop never started.
