---
title: Preserve referenced Swift flags in Xcode projects
date: 2026-12-01
---

When `OTHER_SWIFT_FLAGS` references another build setting without quotes,
Struo now passes all of its arguments to Swift, not just the first.
Quoted paths inside those arguments stay intact. Quoting the reference itself
passes the setting's value as one argument, as in Xcode.
