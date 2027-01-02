---
title: Validation commands fail when something is invalid
date: 2027-01-02
---

`struo query validate-workspace` and the other validation commands used to exit
with 0 even when they found a problem, so a CI step that ran one passed anyway.
They now exit with 1 when the result is invalid. This covers `validate-target`,
`validate-workspace`, `validate-actions`, `validate-module`, `validate-trigger`,
and `struo query script`.

The report is still printed to standard output in the same format. A missing
script or module file counts as invalid. A command that can't run the check,
such as when `struo.star` doesn't parse, still exits with 2.

If a script reads `valid` from the report, let it accept exit code 1. A step that
passed before can now fail on a problem that was already in its report,
including an attribute the target kind doesn't declare, which `struo build`
only warns about.
