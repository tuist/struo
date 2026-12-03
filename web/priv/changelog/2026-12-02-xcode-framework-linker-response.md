---
title: Build Swift frameworks with Xcode linker response files
date: 2026-12-02
---

Struo now reads workspace response files in `OTHER_LDFLAGS` when building
Swift-only Xcode frameworks. Edits to those files invalidate the link, and
Swift header output flags still cannot override the framework's generated header.
Nested includes and relative linker file operands use the native project source
directory, including when the project sits below the workspace root.
Response-derived `-filelist` options report a diagnostic; list archives and
objects explicitly so Struo can track them.
