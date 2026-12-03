---
title: Parallel Swift compilation for mixed Xcode targets
date: 2026-12-02
---

Eligible Xcode apps, app extensions, and mixed frameworks now batch Swift object compilation and emit the Swift module and Objective-C compatibility header separately. Swift compilation no longer waits for local Clang objects. Linker-only response edits can reuse compilation; instrumentation changes still recompile. Applications keep combined compilation and linking for response driver options outside the supported split contract, including sanitizers.
