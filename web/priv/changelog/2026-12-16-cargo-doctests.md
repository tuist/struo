---
title: Cargo workspaces run documentation tests
date: 2026-12-16
---

`struo test` now runs the examples in a Cargo library's documentation, as
`cargo test` does. Each library and procedural macro gets a
`<library>_doc_tests` target in the default test set, and its examples report
as test cases, including `ignore`, `no_run`, and `compile_fail` examples.
