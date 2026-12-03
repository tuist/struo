---
title: "Swift framework linking with static XCFrameworks"
date: 2026-12-01
---

A Swift framework built with `-ObjC` no longer links a static XCFramework twice
when a `-framework` flag names the same archive. Objective-C classes remain
available at runtime even when no source code references them directly.
