---
title: Rebuild Xcode scripts when indirect inputs change
date: 2026-12-30
---

Struo now runs Xcode Run Script phases with a Dependency File on every build.
Previously, editing a file listed only in the script's `.d` file could leave
your app using old generated code, even on a fresh checkout with a shared cache.

Other [script phases](/guide/graph/apple/xcode#script-build-phases) keep their
existing cache behavior.
