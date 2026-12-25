---
title: Build Blood projects
date: 2026-12-25
---

Run `struo build`, `struo test` and `struo run` in a [Blood](https://blood-lang.org)
project, without adding any files. Struo reads `workspace.blood` and `package.blood`,
downloads the compiler your project names, and reuses results between checkouts, CI and
your team. With `--remote`, builds and tests run on your infrastructure provider.

Struo saves the result of every file that Blood hands to Clang, so an edit compiles only
the files it changes. Blood itself still reads the whole program again. While you
edit one program on one computer, `blood build` is faster.

Support is experimental and works with Blood 0.0.22. The [Blood guide](/guide/graph/blood)
shows how to start.
