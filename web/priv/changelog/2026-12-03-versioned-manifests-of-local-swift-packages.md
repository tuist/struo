---
title: Versioned manifests of local Swift packages select tests again
date: 2026-12-03
---

A `Package@swift-*.swift` manifest inside a local path dependency was no longer
a declared input of the package graph. Changing one was reported as a path
without an owner and selected every test as a fallback. These manifests are
graph inputs again, next to `Package.swift`, so a change is fingerprinted and
selects the package's tests as a manifest change.

Any file named like a versioned manifest under the package root now counts,
including one in a directory that is not a package.
