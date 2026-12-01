---
title: "Honor defaults in Xcode build settings"
date: 2026-12-01
---

Struo now uses the `:default=` fallback when an Xcode build setting is unset
or empty. This also works inside computed setting names, so compiler flags
and input paths can select the same settings as Xcode.
