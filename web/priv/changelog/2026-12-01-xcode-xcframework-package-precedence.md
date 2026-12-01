---
title: "Xcode builds avoid duplicate Swift package modules"
date: 2026-12-01
---

When the selected slice of an explicitly linked XCFramework provides a Swift
import, Struo no longer adds a conflicting inferred Swift package dependency.
Explicit package product dependencies are unchanged.
