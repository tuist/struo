---
title: Pinned packages survive cache recompression
date: 2026-12-21
---

`system_dependency` now pins a package's uncompressed content. A binary cache
can recompress a package without breaking your build, and packages compressed
with zstd work. Target kinds get the same check through
`download(extract = "nar")`.
