---
title: Xcode XCFramework lookup without realpath
date: 2026-12-05
---

Struo resolves symlinked Xcode XCFramework references in-process instead of
running `realpath`, so loading an Xcode project no longer needs a `realpath`
program on `PATH`.
