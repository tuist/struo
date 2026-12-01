---
title: "Xcode builds prefer explicitly linked XCFramework modules"
date: 2026-12-01
---

When an explicitly linked XCFramework provides a Swift import, Struo no longer
adds a conflicting dependency on a same-named source target. Consumers that do
not link the XCFramework can still import the source module.
