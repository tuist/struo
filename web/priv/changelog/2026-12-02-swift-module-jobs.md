---
title: Parallel Swift batches for Xcode frameworks
date: 2026-12-02
---

Struo now honors Swift batch mode when compiling and linking Swift-only frameworks. Large frameworks from Xcode projects get more Swift compile jobs based on their source count, with matching scheduler reservations. The job count is independent of the build machine so it does not split shared cache keys across hosts.
