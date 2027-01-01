# `apple_artifact_bundle_import`

An `apple_artifact_bundle_import` makes a prebuilt static library from a Swift Package Manager
`.artifactbundle` available to Apple targets. Declare one for a bundle you have. For a binary target
of a Swift package, Struo creates it.

## Example

```starlark
apple_artifact_bundle_import(
    name = "Example",
    srcs = ["Example.artifactbundle/info.json"],
    bundle = "Example.artifactbundle",
    platform = "macos",
    arch = "arm64",
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_artifact_bundle_import apple-artifact-bundle-import-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `bundle` | string | yes |  | Workspace-relative `.artifactbundle` directory, or a directory that contains exactly one, such as an extracted archive |
| `platform` | string | yes |  | Apple platform whose variant is imported |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device` variant selection; ignored on macOS |
| `arch` | string | no | host architecture | Architecture the variant must support |
| `module_name` | string | no | module map's module | Clang module name |

`platform`, `sdk_variant`, `arch`, and `module_name` don't accept `select()`. One target imports
one variant. To build for both a simulator and a device, declare a target for each `sdk_variant`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `artifact` | The target that downloads or unpacks the bundle, at most one |

## Providers

The target emits `apple_linkable`, `apple_framework`, and `apple_bundle`, so
applications, frameworks, libraries, executables, and test bundles can depend
on it through ordinary `deps` entries.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `framework` |

## How the library is chosen

Struo reads the bundle's `info.json` and takes the `staticLibrary` whose `supportedTriples` match.
As in Swift Package Manager, the architecture, vendor, operating system, and environment have to
agree, and the version of the operating system doesn't count: `arm64-apple-macosx` matches a macOS
build for `arm64`. When nothing matches, the error lists what the bundle offers. A bundle that holds
only programs fails.

The library is linked into the final program. Its module map, and the headers in
`staticLibraryMetadata.headerPaths`, are available to the targets that depend on it, so Swift sources
can `import` the module. `module_name` defaults to the module in that module map.

For a Swift package whose binary target names an `.artifactbundle` by path or URL, such as
`CHegel-0.41.0.artifactbundle.zip`, Struo creates this target and an
[`archive_download`](/reference/prelude/archive_download) for the URL. `bundle` is then the directory the
archive was unpacked into.
