---
title: Earlier Swift modules for Xcode framework builds
date: 2026-12-02
---

Eligible Swift-only frameworks from Xcode projects now emit their importable modules alongside batch compilation. A dependent framework can start compiling as soon as the Swift module and headers are ready, without waiting for the dependency’s linked framework.
