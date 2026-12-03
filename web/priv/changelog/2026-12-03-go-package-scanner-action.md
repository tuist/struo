---
title: "Compile the Go package scanner once per toolchain"
date: 2026-12-03
---

Go package discovery ran its scanner with `go run` inside each probe's isolated
workspace view, where the Go build cache starts empty. Every probe therefore
recompiled the scanner and the standard library, and every source edit ran the
probes again. The scanner is now compiled by its own cached action, keyed on
the selected Go toolchain, and probes run the resulting binary.

On a Go module with 11 probes, a one-line source edit dropped from about 14
seconds to about 1.5 seconds, and a clean build from about 17 seconds to about
6 seconds. Discovered packages and built binaries are unchanged.
