---
title: Swift packages that keep sources outside `Sources` build again
date: 2026-12-03
---

SwiftPM looks for a target without an explicit `path` in the first of
`Sources`, `Source`, `src`, and `srcs` that the package has, and test targets
start with `Tests`. Struo assumed `Sources` and `Tests`, so a package using one
of the other directories lost its targets, and the build failed with a missing
or unresolved target. Struo now follows the same search order for root, local,
and remote packages, including packages referenced from an Xcode project.

The error for a `.package(path:)` dependency outside the workspace again names
the directory to run from, such as `struo -C /path/to/parent`.
