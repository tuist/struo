---
title: "Keep Swift compilation parallel in Xcode apps that link libc++"
date: 2026-12-02
---

Batch-mode Swift compilation can run independently of Clang compilation in Xcode apps that link libraries with flags such as `-lc++` or `-lz`. The final link still waits for both sets of objects.
