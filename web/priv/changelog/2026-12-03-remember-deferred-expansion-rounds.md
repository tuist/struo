---
title: "Remember every round of deferred graph resolution"
date: 2026-12-03
---

Deferred dependency resolution proceeds in rounds, and a round that still
promised unresolved targets was resolved again on every invocation. Struo now
remembers those rounds too. Each distinct request is stored once, and its
arguments are stored as what changed against the request that produced it, so
resolver state carried from round to round is not copied into every record.

A remembered round is reused only when everything it observed still holds.
Editing a manifest or lockfile, or changing an observed environment variable,
resolves the affected rounds again. On a Cargo workspace with 65 resolution
rounds, an unchanged single-target build dropped from about 1.6 seconds to
about 0.7 seconds. The first build after upgrading resolves every round once
more and writes the new records.
