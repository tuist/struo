---
title: Reuse unchanged Xcode builds in mise workspaces
date: 2026-12-02
---

Struo uses the Xcode selected by `DEVELOPER_DIR` or `xcode-select`, even when
an Xcode project uses mise for other tools. Unchanged builds can reuse their
build receipt, and changing the selected Xcode invalidates it.
