---
title: Swift package build-tool plugins build again
date: 2026-12-03
---

A Swift package or Xcode project whose targets apply build-tool plugins failed
to load with "selected Swift package plugins require a resolution-free plugin
planner". Struo now plans those plugins itself. It compiles each plugin once
against the selected toolchain's plugin library, tells it about the package
graph Struo resolved, and runs the prebuild and build commands it declares as
ordinary actions, with the tools those commands need built by Struo for the
host. Swift Package Manager no longer resolves or builds anything on the
plugin's behalf, so a plugin sees the same dependency versions as the rest of
the build.

A plugin is given the files of the package it runs on, and the products and
targets of that package's dependencies. See the
[`swift_package_build_tools`](/reference/prelude/swift_package_build_tools)
reference for what is not yet passed to plugins. Compiled plugins appear in the
graph as [`swift_package_plugin`](/reference/prelude/swift_package_plugin)
targets.
