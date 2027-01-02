---
title: Fetch Git dependencies with Unicode filenames
date: 2026-12-28
---

Struo now accepts Unicode filenames in [Git dependencies](/docs/reference/modules/file-actions#get-source-from-git),
including test fixtures that the build never compiles. It still rejects names
that could overwrite one another on a case-insensitive filesystem.
