---
title: Build Xcode projects from Linux on Tuist macOS sandboxes
date: 2026-12-10
---

A workspace that commits toolchain facts for Xcode can now load its graph on
any machine and run its build actions on single-use Tuist macOS sandboxes. A
Linux computer or CI runner starts the build; each action that misses the
cache boots a sandbox with the selected Xcode, runs there and returns its
outputs to the shared cache.

Each action that uses Xcode runs under the toolchain guard on the sandbox.
Release archives for every platform include the macOS guard, so an
installed Struo uploads it without extra setup. The guard checks
that the sandbox's Xcode matches the committed facts before the command runs,
and an action fails with `toolchain_unavailable` instead of producing results
from a different Xcode. The new `toolchain_roots` execution property tells
Struo where an executor's workers install each toolchain, so path-dependent
actions are keyed and checked against that location. When a group's workers have
a different toolchain, Struo keys the action again with the next group and
skips the rejected group for the rest of the run.

The facts no longer need a Mac either. `struo edit refresh-toolchain-facts
--executor <infrastructure>` measures the toolchain on one sandbox, hashing
only the installation the facts select, and commits the record from any
machine. A toolchain family whose facts need a tool's output can declare
producer actions, which run on the sandboxes under the guard with the network
denied and are cached under the measured installation. `--verify` and
`struo query check-toolchain-facts --executor <infrastructure>` measure the
facts on a sandbox and a Mac at once, without caches, and fail unless both
produce the same record. `struo query graph-repro` copies the committed facts,
so a reproduction of an Xcode graph loads on Linux too.

An outage costs a bounded amount. A sandbox that fails before the command
starts is replaced, retries across the run share one budget, and repeated
infrastructure failures pause new placements, retrying one sandbox each minute,
instead of failing each action slowly.

See [Run actions on macOS sandboxes](/guide/infrastructure/tuist#run-actions-on-macos-sandboxes).
