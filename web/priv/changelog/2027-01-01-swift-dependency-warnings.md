---
title: Match SwiftPM’s warning policy for Git and registry dependencies
date: 2027-01-01
---

A Swift dependency that treats warnings as errors could break your build
when a new compiler introduced a warning. Struo now suppresses Swift warnings
in Git and registry dependencies, as SwiftPM does. Your root package and
dependencies declared with `.package(path:)` keep their warning settings.
