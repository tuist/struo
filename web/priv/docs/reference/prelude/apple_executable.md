# `apple_executable`

Builds an Apple command-line executable without an application bundle. Use it
for a Swift-only or C-only tool, or for a native Xcode tool target.
The binary is ad-hoc codesigned in place.

Linux builds use Swift, xtool's Darwin SDK, and `rcodesign`. The existing
`xcode_developer_dir` attribute selects the SDK bundle's `Developer` directory
on Linux, defaulting to the registered `darwin` Swift SDK. See
[Build iOS Applications on Linux](/guide/graph/apple/linux) for setup.
The `run` verb requires macOS; Apple binaries do not execute on Linux.

## Sources and dependencies

Set the required `platform` and declare Swift or C sources with `srcs`. Deployment
version, SDK variant, developer directory, module name, compiler options, and
linker options follow the [Apple target model](/guide/graph/apple).
Set `swift_parse_as_library` only to override Swift entry-point parsing. When
omitted, sources that include `main.swift` use top-level parsing and other
Swift tools use library parsing.

To run your own commands during the build, use these attributes. Each entry uses
the [build action format](/reference/prelude/apple_application#build-action-format).

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled into the executable |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after linking, before frameworks and resource bundles are placed beside the executable |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after frameworks and resource bundles are in place, before signing |

The `deps` role accepts `apple_linkable`, `apple_framework`,
`apple_swift_plugin`, and `native_linkable` providers. Runtime frameworks and
resource bundles are staged beside the executable. For mixed-language tools,
put the non-Swift code in an `apple_library` dependency.

Struo imports Xcode `com.apple.product-type.tool.host-build` targets as macOS
executables for the build host. These tools require macOS execution and link
dependencies that already target macOS. The `build_tools` role builds an
`apple_executable` before its consumer without linking it into that consumer.
If the host target declares `SWIFT_IMPLEMENTS_MACROS_FOR_MODULE_NAMES`, Struo
passes it to the dependent target's Swift compiler as a plug-in.

## Verbs

The target exposes `build` and `run` with the `default` output group. Running
requires the built executable and its staged runtime dependencies.

```sh
struo query schema apple_executable
struo query example apple_executable apple-executable-minimal
```

See [Xcode Projects](/guide/graph/apple/xcode) when adopting an existing project.
