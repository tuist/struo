---
title: Build Xcode host tools with Struo
date: 2026-12-01
---

Struo now imports Xcode host-build tools as macOS executables, including C-only
tools. Host executables that declare Swift macro implementations are passed to
the dependent target's Swift compiler rather than linked into its product.
