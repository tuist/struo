---
title: Avoid loading a static XCFramework twice
date: 2026-12-01
---

On macOS, a mixed-language framework built with `-all_load` no longer loads
the same archive through both a typed XCFramework dependency and a redundant
`-framework` flag when Struo can prove that both select the same file.
