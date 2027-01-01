---
title: Build and test Dart packages
date: 2027-01-01
---

Struo now reads `pubspec.yaml`. Run `struo lock` to select versions directly
from pub.dev or import `pubspec.lock` into `struo.lock/pub/`. Locking works
without a Dart SDK. With the SDK installed, run `struo build`
to analyze [Dart packages](/docs/guide/graph/dart) and compile command-line
programs, then `struo test` to run each package's tests as one suite.
Tests run every time unless you opt a package into caching with `cache_tests`.
This experimental support covers pub.dev dependencies, direct local paths
inside the project and pub workspace members. It doesn't build Flutter apps.
