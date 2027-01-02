---
title: Expand Xcode file lists before running scripts
date: 2026-12-31
---

Xcode scripts now receive absolute paths in their input and output file lists.
Generators can open entries such as `$(PROJECT_DIR)/metrics.yaml` without
parsing build settings. Struo leaves the original lists unchanged.
