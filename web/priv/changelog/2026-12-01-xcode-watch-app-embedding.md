---
title: Xcode watch app embedding
date: 2026-12-01
---

Struo now honors Xcode Copy Files phases that explicitly embed a watchOS app in
its paired iOS app's `Watch` directory. A target dependency without the copy
phase still builds the watchOS app separately.
