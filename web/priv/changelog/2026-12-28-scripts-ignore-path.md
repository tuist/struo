---
title: Script caches survive PATH changes
date: 2026-12-28
---

Annotated scripts no longer key their cache on your `PATH`, so a laptop and a CI
job can reuse each other's results without setting the same value on both. The
script still runs with your `PATH`. To make it part of the cache key again, add
`# struo env "PATH"`.

`PATH` decides which programs a script finds, so two computers with different
versions of a tool now share one result unless the script says otherwise. Add a
`fingerprint` line for each tool whose version matters, such as
`# struo fingerprint "node --version"`.

Scripts run once more after upgrading, because their cache key changed.
