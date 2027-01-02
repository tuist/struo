---
title: Two builds at once compile a large library once
date: 2027-01-02
---

When two builds ran in one checkout, the second could compile a library of
64 MiB or more that the first had just finished. The first build leaves such a
file to be stored in the cache in the background, and the second took it as
missing. Replacing the file could also make a build that was reading it fail with
"generated input changed during workspace action".

The second build now checks the finished file in the workspace and uses it.
