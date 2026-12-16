---
title: Cargo dependencies with large feature tables resolve
date: 2026-12-16
---

Cargo manifest normalization now budgets its work by the size of the
manifest. Projects that depend on crates with hundreds of features, such as
`objc2-app-kit` 0.3.2 in GPUI, winit, and other macOS GUI stacks, no longer
fail with "Cargo manifest normalization exhausted its work budget".
