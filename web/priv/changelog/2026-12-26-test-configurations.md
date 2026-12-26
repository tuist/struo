---
title: Skip inactive resolvers and collect coverage with build flags
date: 2026-12-26
---

When a target's `target_compatible_with` requirements are unmet, Struo skips its
resolver. Running `struo test --all` no longer needs the tools for those inactive
targets. If you refer to a target the resolver generates, guard the reference
with the same condition.

`struo test --all --coverage-report` now accepts `--config`, so you can select
the same instrumented targets when collecting coverage and choosing tests.
