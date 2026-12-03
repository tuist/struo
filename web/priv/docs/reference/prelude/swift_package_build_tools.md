# `swift_package_build_tools`

Swift package build-tool plugin execution and generated files.

## Description

Native Swift package and Xcode workspace resolvers create these targets for
build-tool plugins. One target compiles each plugin, once, for every target
that applies it. Each target that applies plugins gets a second target that
runs them, runs the commands they declare, and hands the generated files to
the consuming Apple target: generated sources are compiled, generated resources
are packaged, and declared generated headers are available on the consumer's
private header search paths.

Struo plans plugins itself. It compiles the plugin against the selected Swift
toolchain's plugin library, gives it the package graph of the target it runs
on, and reads back the commands it declares. Swift Package Manager does not
resolve, plan, or build anything, so a plugin runs against the versions Struo
selected. The tools a plugin's commands run are built by Struo for the host,
or taken from an executable artifact bundle the plugin's package declares.

Prebuild commands run first, in the order the plugins declared them. Build
commands then run in dependency order. Commands without outputs run when the
consuming package uses Swift tools version 6 or newer. Command failures and
plugin error diagnostics fail the build. Plugin runs and commands inherit the
host environment, execute locally without sandboxing, and bypass caching.
Plugin compilation and normal compilation retain their content-addressed cache.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | yes | | Workspace-relative path of the consuming package (`.` for the root); absolute paths are accepted for compatibility |
| `target_name` | string | yes | | Package target whose plugins run, or the plugin target to compile when `plugin` is set |
| `plugin` | string | no | | Resolver-owned JSON record of one build-tool plugin to compile: its `sources`, `tools_version`, and the host `tools` its commands run |
| `plugin_plan` | string | no | | Resolver-owned JSON plan for one target: its `plugins` in order and the `packages` they are told about. Without it the Swift toolchain plans the plugins |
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

These attributes are not configurable. Prefer the native resolvers over
authoring this synthetic target directly.

## Dependencies

| Role | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_generated_files`, `apple_application`, `apple_executable`, `artifact` | For a planned target, the compiled plugins it applies. For a plugin, the host tools its commands run and extracted artifact bundles |

## Providers and capabilities

The target exposes `build` and provides
[`apple_generated_files`](/reference/modules#apple-generated-files).
Consumers include declared build command outputs and the files a prebuild
command leaves at the top of its output directory, rather than arbitrary files
in the plugin's working directory.

## Compatibility

A plugin is told about the package of the target it runs on, with every
target's files, and about the packages that package depends on, with their
products and targets. It is not given the files of targets in other packages,
build settings such as compilation conditions and linked libraries, or the
files that plugins applied earlier to the same target generated. Tools named
by a plugin resolve to executable targets, executable products, and executable
artifact bundles declared by the plugin's own package; an artifact bundle
vended through another package's product is not found. Host and destination
consumers receive separate outputs.

The request and replies follow the plugin message format of Swift 5.9 through
6.3, which the plugin library decodes; a toolchain that changes the format
needs a matching update.

A target declared by hand with neither `plugin` nor `plugin_plan` is planned by
the selected Swift toolchain instead, through SwiftPM's unsupported multi-root
and native planning interfaces. That path is tested against Apple Swift 6.3.3.
Only the consuming package becomes a planning root, source-control
dependencies use local mirrors at their locked revisions, and planning fails
instead of selecting versions absent from the lockfile.

## Sources

- [Swift package plugins](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Plugins.md)
- [swift-build custom tasks](https://github.com/swiftlang/swift-build/blob/main/Sources/SWBTaskConstruction/TaskProducers/OtherTaskProducers/CustomTaskProducer.swift)
