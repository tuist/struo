---
title: Build and test Dart packages
date: 2027-01-01
---

Struo now reads `pubspec.yaml`. Run `struo lock` to select versions directly
from pub.dev or import `pubspec.lock` into `struo.lock/pub/`. Locking works
without a Dart SDK. Struo pins the installed SDK version or the latest stable
version if Dart is absent. With the pinned SDK installed, run `struo build`
to analyze [Dart packages](/docs/guide/graph/dart) and compile command-line
programs, then `struo test` to run each package's tests as one suite.
Tests run every time unless you opt a package into caching with `cache_tests`.
This experimental support covers pub.dev dependencies, direct local paths
inside the project and pub workspace members. Struo doesn't support Flutter,
private registries or Git dependencies yet.
