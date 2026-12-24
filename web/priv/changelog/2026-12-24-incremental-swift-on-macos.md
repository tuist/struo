---
title: Reuse Swift object files on macOS
date: 2026-12-24
---

When you edit one file in a Swift library, the Swift compiler can now reuse
unchanged objects on your next local Xcode project build. Frameworks targeting
macOS can also reuse the Swift module for small edits such as changing `x + 1`
to `x + 2` in a simple `Int` function. [Enable local execution
state](/guide/graph/apple/xcode#reuse-swift-objects-between-edits) to try it with
unoptimized batch builds. Struo keeps this off by default.
