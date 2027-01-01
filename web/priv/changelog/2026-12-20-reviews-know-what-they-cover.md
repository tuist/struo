---
title: Reviews record the code they covered and report when it changes
date: 2026-12-20
---

A review is worth something only while the code it read is the code you ship.
`struo evidence record` now stores a review's findings together with what the
review covered: the whole workspace except the source directories of targets the
reviewed one doesn't depend on. Findings can come from a review bot, a person,
or a coding agent, in the same shape lint results use.

Before merging, `struo query evidence --stale` lists each target and reviewer
with no review that still covers the code, or whose state Struo can't confirm,
and which files changed when the reviewed commit is present. Coverage depends on
file contents, not commit history, so a review survives a rebase or a squash
merge. `struo evidence export` and `struo evidence import` move reviews from CI
to a developer's checkout, and import checks every record before storing any.

Action evidence is unchanged: `struo query evidence` without the new options
lists action results as before. See [Reviews](/docs/guide/memory/evidence#keep-track-of-reviews).
