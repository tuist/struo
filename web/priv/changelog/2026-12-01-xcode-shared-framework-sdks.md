---
title: Inherited SDKs for shared Xcode frameworks
date: 2026-12-01
---

Struo now uses inherited `SUPPORTED_PLATFORMS` settings when building SDK copies
of a shared Xcode framework. A watchOS app that imports the framework can use
the watchOS copy even when the framework inherits watchOS from the project.
