---
title: "Xcode static XCFramework link boundaries"
date: 2026-12-02
---

Struo no longer explicitly links a static XCFramework solely because an Xcode
source file imports its module. The module stays available to the compiler, and
autolinking and explicit link declarations still work. This avoids duplicate
Objective-C classes and C++ initializers when a dynamic framework already
provides the code.
