---
title: Tests that run together build a shared library once
date: 2027-01-02
---

`struo test` runs test batches at the same time. When two of them needed a
library that wasn't built yet, both could build it, and the second replaced the
file while the first was using it. The run then failed with "generated input
changed during workspace action", although no test had failed. This mostly showed
in Rust workspaces with an empty cache.

The second batch now waits and uses the library the first one built. The same
goes for two `struo build` commands in one checkout.

With a shared HTTP cache, a build could also replace a result it had just stored
on your machine with the one it found in the shared cache when it started, so the
next build ran that step again. It now keeps the result it stored.
