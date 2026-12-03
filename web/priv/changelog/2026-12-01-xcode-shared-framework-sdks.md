---
title: Xcode frameworks shared across inherited SDKs
date: 2026-12-01
---

Struo now builds a shared Xcode framework for each SDK that needs it, so an iOS
app and its watchOS companion can link the same target without using the wrong
binary. Inherited `SUPPORTED_PLATFORMS` settings also apply to frameworks inferred
from source imports. A standalone framework build keeps its usual SDK.
