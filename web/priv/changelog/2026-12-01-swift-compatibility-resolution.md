---
title: Swift compatibility commands keep dependency resolution in Struo
date: 2026-12-01
---

Supported `struo swift -- build` and `struo swift -- test` commands resolve
dependencies through the Struo graph, including packages without a lockfile.
The compatibility router no longer probes dependency metadata to choose a
native fallback. Supported commands fail on ambiguous workspace selection or
graph errors instead of automatically invoking native builds for unlocked
remote dependencies.

The test command discovers first-party tests before scheduling them, uses one
worker, and builds the package products when no tests are declared. Unsupported
invocations still pass their original arguments and exit status through to
the system `swift`.
