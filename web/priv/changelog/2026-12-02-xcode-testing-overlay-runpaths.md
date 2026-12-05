---
title: Keep build-machine testing paths out of app frameworks
date: 2026-12-02
---

Xcode frameworks that import a bundled module such as `XCTestDynamicOverlay`
no longer pick up Xcode's testing runpaths just because the module name starts
with `XCTest`. Frameworks that actually import XCTest or Testing keep the search
paths they need, including multiline imports and backticked module names.
Frameworks also retain these paths when a Swift package or framework dependency
requires either testing module, without adding them to unrelated frameworks.
Applications that consume these modules preserve the testing search paths during
compilation, module emission, and linking too.
