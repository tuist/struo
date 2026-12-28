---
title: Compare build system adoption paths
date: 2026-12-03
---

The [Bazel alternatives guide](/docs/guide/bazel-alternatives#compare-struo-with-bazel-and-buck2)
now compares Struo, Bazel, and Buck2 by adoption path, existing project
definitions, scripts, caching, and remote execution. It explains when to keep
an existing build system and which compatibility limits to check before
trying Struo.

It also separates build caching, affected-test selection, and test batching,
including runner limits and when a full test run is still needed.

The Rust introduction and CMake guide also clarify dependency resolution,
incremental build trees, and action granularity. These are documentation
corrections, not new runtime capabilities or performance claims.
