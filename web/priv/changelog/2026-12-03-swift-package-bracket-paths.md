---
title: Swift packages under directories with glob characters build
date: 2026-12-03
---

A local Swift package in a directory such as `Fixtures[v2]`, or with a source
file named `What?.swift`, failed with "source pattern matches no files". Struo
listed the files it found for each package target and then read those paths
back as patterns, so `[`, `]`, `*` and `?` changed what they matched. Package
target sources are now matched literally, for Swift package workspaces and for
packages referenced from an Xcode project.
