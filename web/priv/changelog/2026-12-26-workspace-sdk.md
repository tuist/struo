---
title: Send a workspace SDK to Linux workers
date: 2026-12-26
---

Apple targets can now use a [workspace SDK bundle](/docs/guide/graph/apple/linux#send-a-workspace-sdk-through-the-cache)
instead of an SDK installed in the worker image. Set `properties.apple.workspace_sdk`
to a directory you have permission to share. Struo sends the directory through
the remote cache and rebuilds affected actions when its contents change.
