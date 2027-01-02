---
title: Mistakes in a target's attributes stop the build
date: 2027-01-02
---

`struo build` now fails when a target sets an attribute its kind doesn't declare,
such as a misspelled name, or a value the kind doesn't accept. It also fails for
an attribute that Struo declares but doesn't support yet, such as `rpath` on
`rust_library`, even when you set it to its default. Before, it printed a warning
and still built, unless the workspace had a generated graph.

A project with one of these mistakes will stop building. To find them all before
you update, run `struo query validate-workspace`.
