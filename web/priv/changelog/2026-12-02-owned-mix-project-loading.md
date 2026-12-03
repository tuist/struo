---
title: Load Mix projects with an owned project DSL
date: 2026-12-02
---

Struo now evaluates supported executable Mix project declarations with its own project DSL on BEAM. Native Mix no longer supplies settings or traverses dependencies during graph loading. Compilation, tasks and release actions can still use native toolchains.

The evaluator preserves supported Elixir helpers, environment-dependent declarations and umbrella application selections. Unsupported Mix APIs and attempts to compile reserved native Mix modules report explicit failures without falling back to native graph loading. Lockfiles must be literal maps.

This change does not complete immutable runtime/input confinement or full Mix compatibility. Metadata evaluation remains uncached. See the [Elixir and Mix guide](/guide/graph/elixir) for supported APIs and limits.
