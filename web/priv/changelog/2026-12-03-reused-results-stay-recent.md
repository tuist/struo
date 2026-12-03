---
title: "Reverted edits keep being reused across later edits"
date: 2026-12-03
---

For an action whose inputs are discovered while it runs, such as a compiler
that reports the files it read, Struo keeps the results of the most recent few
input states so that reverting an edit reuses the earlier build. Reusing an
earlier result did not count as recent use, so after a handful of further edits
the result was dropped and the next revert compiled again.

Reusing an earlier result now moves it to the front. Switching back and forth
between a small set of states, as branch switches and reverts do, keeps reusing
their builds.
