---
title: Resolve Xcode synchronized headers across targets
date: 2026-12-01
---

An imported Xcode target can now include a header from another synchronized
group in its project by basename, without a target dependency or an explicit
header search path. Editing the header recompiles its consumers, and
`USE_HEADERMAP = NO` still disables the lookup.
