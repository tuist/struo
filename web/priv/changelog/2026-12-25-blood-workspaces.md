---
title: Build Blood projects
date: 2026-12-25
---

Run `struo build`, `struo test` and `struo run` in a [Blood](https://blood-lang.org)
project, without adding any files. Struo reads `workspace.blood` and `package.blood`,
downloads the compiler your project names, and reuses results between checkouts, CI and
your team. With `--remote`, builds and tests run on your infrastructure provider.

Struo saves the result of every file that Blood hands to Clang, so an edit compiles only
the files it changes. While you edit on one computer, turn on
[local execution state](/guide/graph/blood#make-edits-faster-on-your-computer): Blood then
keeps its own record of every function, and an edit takes about as long as with
`blood build`.

Support is experimental and works with Blood 0.0.22. The [Blood guide](/guide/graph/blood)
shows how to start.
