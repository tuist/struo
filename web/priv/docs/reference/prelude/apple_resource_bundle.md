# `apple_resource_bundle`

Apple resource bundle.

## Description

Processes resources into a named `.bundle` directory and propagates the bundle
through Apple dependency edges to the final application. Localized resources,
interface files, asset catalogs, and managed object models use the same
resource processing pipeline as application and framework resources.

Processed asset catalogs are compiled together into `Assets.car`, rather than
copied as raw catalog files. Empty catalogs do not produce a compiled output.
WatchKit storyboards in watchOS resource bundles are compiled and linked
together. The bundle includes the files emitted by the linker, preserving
localization directories, rather than the intermediate `.storyboardc` bundles.
Structured resource directories are copied intact without processing their
contents, preserving explicit Swift Package Manager `copy` rules.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform such as `ios`, `macos`, `tvos`, `watchos`, or `visionos` |
| `minimum_os` | string | no | `13.0` | Minimum supported operating system version |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`; ignored on macOS |
| `bundle_name` | string | no | target name | Bundle name. The `.bundle` suffix is added when omitted |
| `bundle_id` | string | no | `dev.struo.<bundle_name>.resources` | Bundle identifier written to generated metadata |
| `resources` | list&lt;string&gt; | no | `[]` | Files and directory roots processed into the bundle |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Ordered serialized scripts run before resource processing |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Ordered serialized resource generators run before packaging |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Ordered serialized scripts run after resource assembly; untracked scripts bypass caching |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Directory roots whose own basename is preserved inside the bundle |
| `xcode_developer_dir` | string | no | active Xcode | Xcode developer directory used to resolve resource tools |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_resource` | Resource bundles propagated alongside this bundle |

## Providers

The target emits `apple_resource`. Its provider contains a deterministic list
of bundle paths and files that downstream applications embed and sign.

## Capabilities

| Capability | Output groups |
| --- | --- |
| `build` | `default`, `bundle` |

## Outputs

| Output | Location |
| --- | --- |
| Resource bundle | `.struo/out/<target>/<bundle_name>.bundle` |
| Property list | `Contents/Info.plist` inside macOS bundles; `Info.plist` inside other bundles |
| Resources | `Contents/Resources` inside macOS bundles; the bundle root on other platforms |

## Example

```toml
[[target]]
name = "AppResources"
kind = "apple_resource_bundle"

[target.attrs]
platform = "ios"
resources = ["Resources/**"]
structured_resources = ["Resources/Fixtures"]
```
