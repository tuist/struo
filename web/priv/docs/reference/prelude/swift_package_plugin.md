# `swift_package_plugin`

One compiled Swift package build-tool plugin.

## Description

Native Swift package and Xcode workspace resolvers create one of these targets
for each build-tool plugin that a target in the graph applies. The target
compiles the plugin's Swift sources against the selected toolchain's plugin
library, together with a small host program that exchanges messages with it.
The plugin compiles once, however many targets apply it, and the result is
cached by content like any other compilation.

Each [`swift_package_build_tools`](/reference/prelude/swift_package_build_tools)
target that applies the plugin depends on this target and runs the compiled
plugin on its own package target. The tools the plugin's commands run are this
target's dependencies, built for the host, or come from an executable artifact
bundle that the plugin's package declares.

Command plugins are not compiled. Run them through Swift Package Manager.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | yes | | Workspace-relative path of the package declaring the plugin (`.` for the root) |
| `plugin_name` | string | yes | | Plugin target to compile |
| `tools_version` | string | no | `5.9.0` | Swift tools version of the declaring package, which selects the plugin API and language version |
| `tools` | string | no | `[]` | Resolver-owned JSON list of the tools the plugin's commands run. An entry has a `name` and the `deps` that may build it, or the `bundle` path of an executable artifact bundle |
| `xcode_developer_dir` | string | no | | Xcode developer directory used to select the host Swift toolchain |

The plugin's Swift sources are the target's `srcs`. These attributes are not
configurable. Prefer the native resolvers over authoring this synthetic target
directly.

## Dependencies

| Role | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `artifact` | Host tools the plugin's commands run and extracted artifact bundles |

## Providers and capabilities

The target exposes `build` and provides
[`swift_package_plugin`](/reference/modules#swift-package-plugin).

## Compatibility

The plugin is compiled for the host in the Swift language mode that matches
the major version of its package's tools version.
A tool resolves to an executable target or product that the plugin depends on,
or to an executable artifact bundle declared by the plugin's own package. An
artifact bundle vended through another package's product is not found.
Build-tool plugins are not supported with the Linux execution toolchain.

## Sources

- [Swift package plugins](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Plugins.md)
- [SwiftPM plugin script runner](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/SPMBuildCore/Plugins/DefaultPluginScriptRunner.swift)
