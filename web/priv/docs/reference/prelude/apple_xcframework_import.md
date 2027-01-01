# `apple_xcframework_import`

An `apple_xcframework_import` makes a prebuilt `.xcframework` available to Apple targets. Declare one
for each platform you build for. For a binary target of a Swift package or a framework in an Xcode
project, Struo creates it.

## Example

```starlark
apple_xcframework_import(
    name = "Example",
    srcs = ["Example.xcframework/Info.plist"],
    bundle = "Example.xcframework",
    platform = "macos",
    arch = "arm64",
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_xcframework_import apple-xcframework-import-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bundle` | string | yes |  | Workspace-relative `.xcframework` bundle or extracted directory containing one XCFramework |
| `platform` | string | yes |  | Apple platform to import the framework for |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`. Ignored on macOS |
| `arch` | string | no | host architecture | Architecture the framework has to support |
| `module_name` | string | no | selected framework name | Framework module name |

`platform`, `sdk_variant`, `arch`, and `module_name` don't accept `select()`. One target imports
one part of the bundle. To build for both a simulator and a device, declare a target for each
`sdk_variant`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `artifact`, `apple_framework` | The target that downloads or unpacks the bundle, and other prebuilt frameworks that this one imports |

For a bundle in a ZIP archive, use [`archive_extract`](/reference/prelude/archive_extract) or
[`archive_download`](/reference/prelude/archive_download).

List every prebuilt framework whose module the Swift interfaces of this one import. Targets that
compile against this framework then see those modules too. A static framework is still linked only by
targets that depend on it directly. Struo adds these entries for frameworks it finds in an Xcode
project, but it can't read them from a ZIP archive.

## Providers

The target emits `apple_linkable`, `apple_framework`, and `apple_bundle`, so
applications, frameworks, libraries, and test bundles can depend on it through
ordinary `deps` entries.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `framework` |

## How the framework is chosen

Struo reads the bundle's `Info.plist` and takes the part whose platform, variant, and architecture
match. It fails when none does, or when a file is missing. Struo looks at the binary to tell a static
library, which it links into the program, from a dynamic one, which it links and embeds.

Nothing is copied or compiled again. The headers and module map of a static library are available to the
targets that depend on it. `module_name` defaults to the name of the framework, or to the module in the
module map of a static library that has one.
