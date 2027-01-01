# `apple_resource_bundle`

An `apple_resource_bundle` processes images, strings, and other resources into a `.bundle` that ends
up in the application that depends on it. Declare one for resources that belong to no single library.
[`apple_library`](/reference/prelude/apple_library) can make a bundle for its own.

## Example

```starlark
apple_resource_bundle(
    name = "AppResources",
    platform = "ios",
    resources = ["Resources/**"],
    structured_resources = ["Resources/Fixtures"],
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_resource_bundle apple-resource-bundle-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform such as `ios`, `macos`, `tvos`, `watchos`, or `visionos` |
| `minimum_os` | string | no | `13.0` | Oldest version of the operating system to support |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`; ignored on macOS |
| `bundle_name` | string | no | target name | Bundle name. The `.bundle` suffix is added when omitted |
| `bundle_id` | string | no | `dev.struo.<bundle_name>.resources` | Bundle identifier written to generated metadata |
| `resources` | list&lt;string&gt; | no | `[]` | Files and directory roots processed into the bundle |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before resources are processed, in order |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run before the bundle is assembled, in order |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the bundle is assembled, in order |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Directory roots whose own basename is preserved inside the bundle |
| `xcode_developer_dir` | string | no | active Xcode | Xcode developer directory used to resolve resource tools |

The three `_actions` attributes hold entries in the
[build action format](/reference/prelude/apple_application#build-action-format). They don't accept
`select()`, and neither do `platform`, `sdk_variant`, `bundle_name`, and `bundle_id`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_resource` | Resource bundles propagated alongside this bundle |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

## Providers

The target emits `apple_resource`. It lists the
bundles and their files for the application that embeds and signs them.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `bundle` |

## Outputs

| Output | Location |
| --- | --- |
| Resource bundle | `.struo/out/<target>/<bundle_name>.bundle` |
| Property list | `Contents/Info.plist` inside macOS bundles; `Info.plist` inside other bundles |
| Resources | `Contents/Resources` inside macOS bundles; the bundle root on other platforms |

## How resources are processed

Asset catalogs are compiled together into `Assets.car`, and localized files, interface files, and Core
Data models are compiled as in an application. An empty catalog gives no file. Directories in
`structured_resources` are copied as they are, like `copy` rules in a Swift package.

On watchOS, storyboards are compiled and linked together. The bundle holds the linked files and no
`.storyboardc` bundles.
