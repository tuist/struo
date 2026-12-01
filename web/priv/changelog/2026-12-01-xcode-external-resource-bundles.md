---
title: Copy external Xcode resource bundles
date: 2026-12-01
---

Struo now copies `.bundle` directories referenced by absolute path outside the
workspace when they belong to an Xcode target's Resources phase. Nested files
stay in the bundle, and targets that do not select it are unchanged.
