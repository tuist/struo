---
title: Use the declared context for discovered Dockerfiles
date: 2026-11-30
---

When Compose or Bake points a discovered Dockerfile at a different local build
context, Struo uses that context for builds and lint. This lets Dockerfiles in
subdirectories access shared files at the workspace root without a separate
Struo target. See [Container Images](/docs/guide/graph/containers).
