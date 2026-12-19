---
title: Faster output directory checks on macOS
date: 2026-12-19
---

On macOS, Struo now reads a directory and the metadata of everything in it
with a few system calls, instead of one call per file. Unchanged builds check
every file in each cached output directory, so builds whose outputs hold many
files spend less time confirming that nothing changed. The check looks at the
same details of each file as before, so it catches the same changes.
