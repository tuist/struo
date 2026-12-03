---
title: Avoid spurious framework copy collisions in Xcode unit tests
date: 2026-12-03
---

Unhosted iOS Simulator unit tests no longer fail when a source-built framework and a prebuilt XCFramework slice have the same name and neither is in the test target's Copy Files phase. Explicit copies are preserved, and two explicit copies to the same destination still report a collision.
