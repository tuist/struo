---
title: Reviews record the code they covered and report when it changes
date: 2026-12-20
---

`struo evidence record` stores a review's findings together with what the
review covered: the whole workspace except the source directories of targets
the reviewed one cannot reach, as the build graph declares them. Findings can
come from a review bot, a person, or a coding agent's harness, in the same shape
lint results use.

`struo query evidence --stale` then lists each target and reviewer whose latest
review no longer covers the code, with the files that changed. Coverage depends
on file contents, not commit history, so a review survives a rebase or a squash
merge. `struo evidence export` and `struo evidence import` move reviews from CI
to a developer's checkout, and import checks each record against the repository
before storing it.

Action evidence is unchanged: `struo query evidence` without the new options
lists action results as before. See [Reviews](/docs/guide/memory/reviews).
