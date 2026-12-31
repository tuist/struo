---
title: Build static libraries linked by Xcode product reference
date: 2026-12-31
---

Linking `libStorage.a` in Link Binary With Libraries now builds its `Storage`
target before compiling the consumer. You no longer need to add the same
library to Target Dependencies to make its Swift module available.
