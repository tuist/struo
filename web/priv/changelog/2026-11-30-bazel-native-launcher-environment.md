---
title: Declare environment variables for the Bazel analysis bridge
date: 2026-11-30
---

Set `native_tool_env` on a Bazel workspace target when the analysis bridge needs
a launcher-only environment variable, such as `LD_LIBRARY_PATH` for Python.
These values are not passed to Bazel's client environment or to build actions.
The bridge still runs with sandbox confinement and does not inherit the parent
environment.
