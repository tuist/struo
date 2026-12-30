---
title: Swift packages compile in parallel
date: 2026-12-29
---

Struo can compile several small Swift package libraries at once. Larger modules
can use up to eight compiler jobs by default. If your package already sets `-j`,
Struo keeps your setting.

When a Git tag matches the revision in `Package.resolved`, Struo can fetch and
check several dependencies at once. If a batch fails, Struo retries resolution
one choice at a time. An unavailable version only blocks the build if the
resolver needs it.

On macOS, Swift packages with a lockfile can look up Xcode tools and SDKs
once per build. Each manifest gets its own copy of the results, so one
package cannot change the paths another package uses.
