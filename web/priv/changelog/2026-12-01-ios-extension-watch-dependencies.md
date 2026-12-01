---
title: Keep watchOS products out of iOS extension builds
date: 2026-12-01
---

iOS extensions with a build-order dependency on a watchOS app no longer pass
the watch app's modules or frameworks to the iOS compiler and linker. Struo
still builds the watch app first.
