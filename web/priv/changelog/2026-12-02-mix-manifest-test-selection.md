---
title: Affected test selection for Mix manifests
date: 2026-12-02
---

Struo now selects an application's tests and its dependents' tests when that
application's `mix.exs` changes. A change to an umbrella's root manifest selects
tests of the detected children that share its lockfile. A child manifest change
leaves unrelated sibling suites out.
