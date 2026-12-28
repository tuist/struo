---
title: Share dependency lookups through Struo’s HTTP cache
date: 2026-12-28
---

`struo cache serve` can now keep the first answer to a dependency lookup even
when two builds try to save different answers at once. Both builds use the same
answer. Upgrade the client and server together. If you use a proxy, follow the
[HTTP cache guide](/docs/guide/infrastructure/http-cache) to allow create-only uploads.
