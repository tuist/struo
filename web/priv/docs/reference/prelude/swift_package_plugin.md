# `swift_package_plugin`

A `swift_package_plugin` compiles one Swift package build-tool plugin.
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) and
[`xcode_workspace`](/reference/prelude/xcode_workspace) create one for each plugin that a target
applies. You don't usually declare it yourself. A
[`swift_package_build_tools`](/reference/prelude/swift_package_build_tools) target then runs it.

Print a package that has one:

```sh
struo query example swift_package_plugin swift-package-build-tools
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | yes | | Workspace-relative path of the package declaring the plugin (`.` for the root) |
| `plugin_name` | string | yes | | Plugin target to compile |
| `tools_version` | string | no | `5.9.0` | Swift tools version of the declaring package, which selects the plugin API and language version |
| `tools` | string | no | `[]` | Resolver-owned JSON list of the tools the plugin's commands run. An entry has a `name` and the `deps` that may build it, or the `bundle` path of an executable artifact bundle |
| `xcode_developer_dir` | string | no | | Xcode developer directory used to select the host Swift toolchain |

The plugin's Swift files are the target's `srcs`. None of these attributes accept `select()`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `artifact` | Host tools the plugin's commands run and extracted artifact bundles |

## Providers and verbs

The target emits `swift_package_plugin`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

See [Swift Package Plugin](/reference/modules/providers#swift-package-plugin) for the provider's fields.

## How a plugin compiles

Struo compiles the plugin for the host against the plugin library of the selected toolchain,
with a small program that exchanges messages with it. The language mode follows the major
version of the package's tools version. The plugin compiles once, however many targets apply it,
and the result is cached.

The tools its commands run are dependencies of this target, built for the host, or come from an
executable artifact bundle. A tool must be an executable target or product that the plugin
depends on, or an artifact bundle declared by the plugin's own package. Struo does not find a
bundle that comes through another package's product.

Command plugins are not compiled. Run them with Swift Package Manager. Build-tool plugins do not
work with the Linux execution toolchain.

## Sources

- [Swift package plugins](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Plugins.md)
- [SwiftPM plugin script runner](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/SPMBuildCore/Plugins/DefaultPluginScriptRunner.swift)
