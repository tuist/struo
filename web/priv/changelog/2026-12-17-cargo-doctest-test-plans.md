---
title: Cargo documentation tests work with test plans and coverage
date: 2026-12-17
---

`struo query test-plan`, `struo test --coverage-report`, and coverage-based
test selection no longer fail on Cargo workspaces whose libraries have
documentation tests. They stopped with "doctests link against the library they
document" even though the library was in the graph.
