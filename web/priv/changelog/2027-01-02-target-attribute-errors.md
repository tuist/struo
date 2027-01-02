---
title: Mistakes in a target's attributes stop the build
date: 2027-01-02
---

`struo build` now fails when a target sets an attribute its kind doesn't declare,
such as a misspelled name, or a value the kind doesn't accept. Before, it printed
a warning and still built, unless the workspace had a generated graph.

A project that builds with these warnings today will stop building. To find every
mistake before you update, run `struo query validate-workspace`.
