---
title: Discover build and test scripts in plain pnpm workspaces
date: 2026-11-30
---

Struo now discovers `build` and `test` scripts in pnpm workspaces without
Turborepo or Nx. With a supported lockfile, Struo links dependencies without
running `pnpm install`, stages declared build products for dependent packages,
and caches build outputs and test suite results. Declare build products in
`struo.toml`; Struo does not infer output paths from scripts.
