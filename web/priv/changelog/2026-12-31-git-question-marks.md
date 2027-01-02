---
title: Fetch Git dependencies with question marks in filenames
date: 2026-12-31
---

On macOS and Linux, Struo now keeps literal `?` characters in
[Git dependencies](/docs/reference/modules/file-actions#get-source-from-git). This lets
projects use Dip 7.1.1 without renaming a Swift playground page. Windows
still rejects these names and now shows the offending path.

The first build after upgrading may fetch Git dependencies again so older
clients sharing the cache never restore a checkout they would reject.
