---
title: "Build every selected root in one session"
date: 2026-12-03
---

A `struo build` that selects several roots, such as a build without a target,
now loads the graph once and builds all of them through one scheduler run.
Each root used to get its own session, which reloaded the graph and looked up
the closure the roots share once per root. On a Cargo workspace with 15
buildable roots, an unchanged build dropped from about 23 seconds to under one
second, and Struo's own peak memory from about 1.1 GB to under 200 MB.

Results are reported in the same order with the same action digests. They are
written once every root has finished, so a failing root now fails the build
before any result is printed. Building one target is unchanged.
