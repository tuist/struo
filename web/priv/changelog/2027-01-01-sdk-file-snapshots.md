---
title: Build a graph from files in your app
date: 2027-01-01
---

You can now pass [a snapshot of files](/reference/sdk#file-snapshots) to each Struo SDK
without checking out a repository. Include `struo.star`, pass its source separately or declare
targets in your program. The SDK resolves `load()` from the module paths you supply.

In a [browser tab](/guide/sdk/javascript/browser#build-a-graph-in-the-browser), Struo evaluates
Starlark and schedules `genrule`, `filegroup` and `alias` targets. A remote executor runs
the commands and stores the outputs. Native SDKs use a temporary working directory.
