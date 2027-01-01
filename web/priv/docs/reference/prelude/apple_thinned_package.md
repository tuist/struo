# `apple_thinned_package`

An `apple_thinned_package` makes the version of an app that one device model would download from the
App Store, as an `.ipa` file. Declare one for each device model to measure the size of your app, for
example with
[Sentry's size analysis](https://docs.sentry.io/platforms/apple/guides/ios/size-analysis/#app-thinning).

## Example

```starlark
apple_application(
    name = "HelloDevice",
    srcs = ["Sources/**/*.swift"],
    platform = "ios",
    sdk_variant = "device",
    bundle_id = "dev.struo.Hello",
    minimum_os = "17.0",
)

apple_thinned_package(
    name = "HelloSizeAnalysis",
    deps = ["./HelloDevice"],
    device_model = "iPhone17,1",
)
```

Build the archive with:

```sh
struo build HelloSizeAnalysis
```

Print the complete starter, with its source files:

```sh
struo query example apple_thinned_package apple-thinned-package-minimal
```

Building needs macOS with Xcode.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `device_model` | string | yes |  | One non-empty Apple device model identifier, such as `iPhone17,1`; `all` is reserved. Doesn't accept `select()` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application` | Exactly one device application to thin and package |

The application must set `platform = "ios"` and `sdk_variant = "device"`.
Simulator and desktop applications fail before the build starts.

## Providers

The target emits `apple_thinned_package`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `default`, `ipas`, `manifest` |  |

## Outputs

| Output | Location |
| --- | --- |
| Device-specific archives | `.struo/out/<target>/ipas/*.ipa` |
| Package manifest | `.struo/out/<target>/thinned-packages.json` |

Archive names contain the product and device model. Runs of characters outside
English letters, numbers, `.`, `_`, and `-` become one `-`, and leading or
trailing hyphens are removed. For example, `iPhone17,1` becomes `iPhone17-1`.
When Xcode returns multiple records, every archive receives a one-based suffix
such as `-1` or `-2`. When Xcode produces no variant for `device_model`, the build
fails instead of returning a universal archive. Check the model identifier.

Use the archives only to measure size. Struo signs them ad hoc, so you can't install them on a device or
submit them to the App Store. To install the application on a device, build it with
[development signing](/reference/prelude/apple_application#development-signing).

The manifest, in the `struo.apple.thinned-package.v1` format, records the device model you asked for,
every archive, and the devices Xcode says each one is for.
