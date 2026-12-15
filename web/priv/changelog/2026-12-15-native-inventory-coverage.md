---
title: Report native inventory gaps alongside known dependencies
date: 2026-12-15
---

Dependency reports now include selected Bazel repositories, installed Nx and
Turbo packages, matching installed CocoaPods specifications, and unversioned
Apple prebuilt imports. Reports preserve known versions without guessing public
vulnerability coordinates from repository or bundle names.

Opaque CMake, Dockerfile and delegated React Native native builds now mark
their inventory coverage incomplete. Other resolved dependencies in the same
build remain visible, but they cannot make an unknown native inventory appear
complete. Installed-package and prebuilt-import inventories also remain partial.

Providers receive these records through the existing negotiated dependency
inventory protocol. Unmapped or unreported packages are not evidence that a
build has no vulnerabilities.
