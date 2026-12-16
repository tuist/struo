---
title: Faster local cache restoration and more reliable incremental builds
date: 2026-12-16
---

Struo restores local cached files without an extra full-file staging copy and
preserves the filesystem watcher's saved position when checking existing
outputs. Unchanged outputs no longer cause an avoidable graph-cache fallback.

Cargo workspaces that opt into local incremental compilation now support large
compiler configurations without exceeding the state compatibility key's size
limit. Linux filesystem watchers also support workspaces with long cache paths.

The scheduler shares repeated definition-input groups to reduce traversal work
while preserving input precedence and partial-output handling.
