---
title: Xcode framework embedding can omit build interfaces
date: 2026-12-02
---

Struo honors Remove Headers On Copy when embedding frameworks into an Xcode app. The embedded copy omits headers and modules, while the original framework still provides them to compilation.
