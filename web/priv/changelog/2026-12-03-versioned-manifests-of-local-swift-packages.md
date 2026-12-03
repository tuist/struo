---
title: Versioned manifests of local Swift packages select tests again
date: 2026-12-03
---

A `Package@swift-*.swift` manifest inside a local path dependency was no longer
a declared input of the package graph. Changing one was reported as a path
without an owner and selected every test as a fallback. These manifests are
sources of the package workspace again, like `Package.swift`, so a change
selects the package's tests as a manifest change. A file counts when it sits
next to a `Package.swift` and names a Swift version of up to three numeric
components.
