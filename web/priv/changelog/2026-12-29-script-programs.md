---
title: Run npm commands in scripts without installing Node
date: 2026-12-29
---

Add `# struo use "node@22.24.0"` and `# struo use "npm:vitest"` to a shell
script. Struo prepares Node and the Vitest version in your npm lockfile for the
machine running the tests. The script can call `vitest run` directly.

See [Script Dependencies](/guide/scripted/dependencies) for a complete example.
