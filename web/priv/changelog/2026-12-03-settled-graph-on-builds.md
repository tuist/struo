---
title: "Builds reuse the settled dependency graph"
date: 2026-12-03
---

Resolving a graph with deferred dependencies takes several rounds, and every
build that could not reuse its receipt replayed those rounds one after
another, even when only a source file had changed. Struo already recorded the
graph those rounds settle into, together with everything the rounds observed,
but only read-only queries used it.

Builds now start from that settled graph when everything it observed still
holds: manifests, lockfiles, directory listings, probed paths, and the
environment are checked against the filesystem first. Any difference, such as
a new binary under `src/bin`, a manifest or lockfile edit, or a changed
compiler flag, resolves the graph again as before. On a Cargo workspace with
65 resolution rounds, a one-line edit dropped from about 1.3 seconds to about
0.9 seconds, and switching back to content that was already built dropped from
about 0.8 seconds to about 0.2 seconds. An unchanged build of every workspace
target dropped from about 0.8 seconds to about 0.4 seconds.
