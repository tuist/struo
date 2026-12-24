---
title: Create built-in targets from your own resolvers
date: 2026-12-24
---

A resolver in your own `.star` module can now create targets of built-in kinds, such
as `genrule`, or promise them with `defer_graph`. Loading used to fail with
`unknown_target_kind` unless the workspace declared a target of that kind itself.
