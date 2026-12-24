# `apple_xcframework_import`

Prebuilt XCFramework import.

## Description

Selects one platform and architecture slice from a prebuilt `.xcframework` and
exposes it to Apple consumers as a framework or static-library dependency. The bundle's
`Info.plist` is read to find the slice whose supported platform, platform
variant, and architecture match the requested ones. The selected framework's
linkage is detected from its binary, so a static slice is linked into the
consumer while a dynamic slice is linked and embedded. The build fails when no
slice matches, or when the bundle lacks its `Info.plist` or the selected slice.

The bundle is consumed where it sits. Nothing is recompiled. A static-library
slice exports its headers and module map to downstream compilation, then links
its archive into the final consumer. The module name defaults to the selected
framework name, or to the static-library module map when one is present.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bundle` | string | yes |  | Workspace-relative `.xcframework` bundle or extracted directory containing one XCFramework |
| `platform` | string | yes |  | Apple platform whose slice is imported |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device` slice selection; ignored on macOS |
| `arch` | string | no | host architecture | Architecture the slice must support |
| `module_name` | string | no | selected framework name | Framework module name |

`platform`, `sdk_variant`, `arch`, and `module_name` are not configurable by
platform select. One target imports one slice. To build for both a simulator and
a device, declare a target for each `sdk_variant`.

## Providers

The target emits `apple_linkable`, `apple_framework`, and `apple_bundle`, so
applications, frameworks, libraries, and test bundles can depend on it through
ordinary `deps` entries.

`deps` accepts `artifact` and `apple_framework` providers. An `artifact` is the
archive that materializes the bundle: for a SwiftPM binary target, the native
resolver extracts a local ZIP through `archive_extract` or downloads a
checksum-pinned remote archive through `archive_download` before the import
reads the bundle.

An `apple_framework` is another prebuilt framework whose module this
framework's Swift interfaces import. List every one of them. Their modules
become visible to targets that compile against this framework. A static
framework is still linked only by the targets that depend on it directly.
Native Xcode discovery adds these edges from the selected slice. It does not
infer module imports from local ZIP contents; consumers must declare those
module dependencies.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `framework` |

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
