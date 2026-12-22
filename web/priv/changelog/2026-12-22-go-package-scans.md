---
title: Go edits no longer reevaluate every package
date: 2026-12-22
---

In a Go module, editing code below a file's imports no longer makes Struo work out
every package again. Struo scans directories separately and reuses the scans your
edit didn't touch, including scans from a shared cache. In a module with more than
64 directories, it scans them in 64 groups. The first build after upgrading scans
the whole module once.

If your `struo.toml` lists `**/*.go` in a `go_workspace` target's
`resolver_inputs`, remove it. Struo finds Go files itself, and the pattern makes
it read every one of them before the build.
