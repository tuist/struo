---
title: Loops check their inputs
date: 2027-01-02
---

Each input of a loop names a JSON Schema. Struo now checks the value you pass
against it, and refuses one that doesn't match before the run starts. An
unquoted number, such as `--input version=2.1`, still works for a text input.

The commands that a waiting loop prints now include the `--input` they need, so
you can copy them as they are.
