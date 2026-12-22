---
title: Script caches survive HOME changes
date: 2026-12-22
---

On Linux and macOS, annotated scripts no longer key their cache on your
`HOME`, so users with different home directories can reuse each other's
results. Scripts in workspaces with a mise toolchain already worked this way,
and their fingerprint commands now see your home directory instead of a
placeholder. A script that runs on your machine still sees your home
directory. A script whose output contains the home path, or that reads files
from your home directory, can declare `# struo env "HOME"`, which makes it part
of the cache key.

`PATH` stays part of the key because it decides which programs the script
runs. On Linux and macOS, scripts in workspaces without a mise toolchain run
once more after upgrading, because their cache key changed.
