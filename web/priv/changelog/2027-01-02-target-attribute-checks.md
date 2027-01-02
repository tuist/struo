---
title: Builds point out mistakes in a target's attributes
date: 2027-01-02
---

`struo build` used to ignore an attribute that a target kind doesn't declare, such
as a misspelled name, and a value the kind doesn't accept. It now prints a warning
that names the target and the attribute, and still builds.

A missing required attribute stops the build before the target kind runs, with
the name of the attribute instead of a traceback.

To find every mistake at once, run `struo query validate-workspace`. It exits
with 1 when there are any.
