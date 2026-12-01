---
title: Struo restores Nx output fallbacks from cache
date: 2026-12-01
---

Struo now asks Nx to resolve build outputs declared with a fallback, such as
`{options.outputPath ?? dist/{projectRoot}}`. A cache hit restores the
matching files even if the output directory was deleted.
