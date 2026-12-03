---
title: Build one Swift package target on a fresh checkout
date: 2026-12-03
---

`struo build` and `struo test` accept the name of a single Swift package
target, such as `SwiftPackageGraph_…_MyPackage_MyLibrary`, before the package
graph has settled. Until now only snippet targets could be selected that way,
and any other target name failed with "no target matches" until a whole-package
build had run. Struo now resolves the package and then selects the requested
target, so only that target's dependencies are built.
