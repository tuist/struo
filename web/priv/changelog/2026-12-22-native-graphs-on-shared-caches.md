---
title: Native Cargo and Go builds on shared caches
date: 2026-12-22
---

Projects that Struo reads from `Cargo.toml` or `go.mod` now build with a Tuist
cache or any other Remote Execution API cache. They used to stop with an error,
because Struo keeps the first answer to each registry lookup and these services
can't guarantee that only one first answer is stored.

Struo now looks for a stored answer, adds one only when there is none, and uses
what the service holds. If two machines ask first at the same moment, each can
finish that build with its own answer, and later builds agree on one. HTTP caches
still refuse these lookups.

`go_workspace` also has a new `metadata_refresh` setting, as Cargo already did.
Change its value to look modules up again, for example after the service deletes
part of a stored answer. See
[retained answers](/reference/infrastructure/cache#retained-answers).
