# `swift_package_build_tools`

A `swift_package_build_tools` runs the build-tool plugins of one Swift package target and passes
the files they generate to the Apple target that compiles it.
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) and
[`xcode_workspace`](/reference/prelude/xcode_workspace) create one for each package target with
such plugins. You don't usually declare it yourself.

Print a package that has one:

```sh
struo query example swift_package_build_tools swift-package-build-tools
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | yes | | Workspace-relative path of the consuming package (`.` for the root); absolute paths are accepted for compatibility |
| `target_name` | string | yes | | Package target whose plugins run |
| `plugin_plan` | string | no | | Resolver-owned JSON plan for the target: its `plugins` in order and the `packages` they are told about. Without it the Swift toolchain plans the plugins |
| `dependencies` | map&lt;string,string&gt; | no | `{}` | Resolver-owned JSON records keyed by package identity, each containing its checkout `path`, authoritative `pin`, and manifest `locations`; read only when the Swift toolchain plans the plugins |
| `per_language_clang_flags` | map&lt;string,string&gt; | no | `{}` | Resolver-owned JSON flag arrays keyed by `c` or `cxx`, applied to generated native sources |
| `traits` | list&lt;string&gt; | no | `[]` | Enabled package traits |
| `declares_traits` | bool | no | `false` | Whether the package declares traits, including an explicitly empty resolved selection |
| `build_role` | string | no | `destination` | `tools` for host consumers or `destination` for application consumers |
| `platform` | string | no | `macos` | Destination platform |
| `minimum_os` | string | no | `13.0` | Minimum destination operating system version |
| `sdk_variant` | string | no | `simulator` | Destination SDK variant |
| `configuration` | string | no | `Debug` | Names containing `debug` or `development`, case-insensitively, select debug; other names select release |
| `xcode_developer_dir` | string | no | | Xcode developer directory |

None of these attributes accept `select()`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `swift_package_plugin` | Compiled build-tool plugins the target applies |

## Providers and verbs

The target emits `apple_generated_files`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

Consumers receive the outputs that build commands declare and the files that a prebuild command
leaves at the top of its output directory. They do not receive other files from the plugin's
working directory. See [Apple Generated Files](/reference/modules/providers#apple-generated-files) for the
fields.

## How plugins run

Struo plans the plugins itself. It gives each compiled
[plugin](/reference/prelude/swift_package_plugin) the package graph of its target and reads back
the commands the plugin declares. Swift Package Manager does not resolve, plan, or build
anything, so a plugin sees the versions that Struo selected. Struo builds the tools that the
commands run, or takes them from an executable artifact bundle in the plugin's package.

Prebuild commands run first, in the order the plugins declared them. Build commands follow in
dependency order. Commands without outputs run when the package uses Swift tools version 6 or
newer. A command that fails, or a plugin that reports an error, fails the build.

Generated sources are compiled, generated resources are packaged, and declared generated headers
are on the consumer's private header search paths. Consumers for the host and for the
destination platform get separate outputs.

Plugins and their commands inherit your environment, run locally without a sandbox, and are
never cached. Compiling the plugins and the package is cached as usual.

## What a plugin can see

A plugin gets the package of its target with every target's files, and the products and targets
of the packages it depends on. It does not get the files of targets in other packages, build
settings such as compilation conditions and linked libraries, or files that earlier plugins
generated for the same target.

A tool name resolves to an executable target, product, or artifact bundle of the plugin's own
package. Struo does not find an artifact bundle that comes through another package's product.

Struo speaks the plugin message format of Swift 5.9 through 6.3. A toolchain that changes the
format needs a matching Struo release.

## Targets declared by hand

Without `plugin_plan`, the selected Swift toolchain plans the plugins through unsupported Swift
Package Manager interfaces. That path is tested with Apple Swift 6.3.3. Only the consuming
package is planned, source-control dependencies come from local copies at their locked
revisions, and planning fails instead of choosing a version that is not in the lockfile.

## Sources

- [Swift package plugins](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Plugins.md)
- [swift-build custom tasks](https://github.com/swiftlang/swift-build/blob/main/Sources/SWBTaskConstruction/TaskProducers/OtherTaskProducers/CustomTaskProducer.swift)
