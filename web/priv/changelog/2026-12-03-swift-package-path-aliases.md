---
title: Two spellings of one local Swift package no longer conflict
date: 2026-12-03
---

A local package can be reached through more than one spelling of its
directory: through a symbolic link, or with different letter case on a
case-insensitive file system. When an Xcode project referenced
`Packages/Shared` and another package depended on `../shared`, Struo treated
them as two packages with the same identity and stopped with "Swift package
resolution conflict". Struo now resolves local package paths inside the
workspace to the directory they name before comparing them, so both
references select the same package and its targets are lowered once.
