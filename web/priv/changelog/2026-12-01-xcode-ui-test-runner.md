---
title: Build iOS simulator UI test runners with Xcode 27.2
date: 2026-12-01
---

Struo now builds [iOS simulator UI test bundles](/docs/reference/prelude/apple_test_bundle) with Xcode 27.2, which no longer ships `XCUnit.framework`. Struo still embeds the framework when the selected Xcode provides it.
