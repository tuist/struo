# Build iOS Applications on Linux

If your build jobs run on Linux, you can compile an iOS app there and inspect the resulting `.app` bundle. You'll need your own copy of Apple's SDK and a matching Swift compiler. Keep a Mac for running and testing the app.

::: cards
- checkup_list [Check a Linux iOS build](/reference/prelude/apple_application): Check the tools on your Linux machine and try a build for an iPhone.

  Help me check whether this Linux host can build one iOS app with Struo. Read https://struo.run/docs-markdown/guide/graph/apple/linux for the exact steps. Inspect the installed Swift toolchain, Darwin SDK, signing tool, and any resource tools before making changes.

  Use existing sources or the small local example, with device variants on the app and its libraries. Build twice, report the app bundle path and cache reuse, and distinguish build verification from running or testing, which needs a Mac. Report missing tools instead of installing them without approval.

  Keep changes local. Do not download or upload Apple SDKs, access signing secrets, change provisioning, install on devices, publish, deploy, push, or change shared infrastructure without approval. Show the diff and verification gaps.
:::

<!-- reference -->

## Prerequisites

You need a Linux computer, on ARM64 or x86_64, and a copy of Xcode downloaded from
Apple with your Apple ID. Struo doesn't download or redistribute Apple's SDK. You
don't need Docker.

Install these tools:

- A Swift toolchain for Linux with the same Swift version as your Xcode.
- [xtool](https://xtool.sh), which installs the Darwin SDK from your `Xcode.xip`.
- `rcodesign`, which signs the app.
- `actool`, `momc`, and `ibtool` for Linux, only if you use asset catalogs, Core
  Data models, storyboards, or xibs.
- `llvm-lipo`, only if you build libraries for several architectures.

Install the SDK and check that the list includes `darwin`:

```sh
xtool sdk install /path/to/Xcode.xip
swift sdk list
```

The [omarchy-apple-dev](https://github.com/joshuaswarren/omarchy-apple-dev)
project can install all of this for you. Its installer supports Omarchy, which is
based on Arch Linux. It also provides the resource tools, and decides which
resource formats they support:

```sh
XCODE_XIP=/path/to/Xcode.xip ./install-toolchain.sh
```

Install the SDK with the Clang that comes with your Swift toolchain. The headers
of another Clang version can make SwiftUI fail to compile.

## Declare targets

Struo can't read an `.xcodeproj` on Linux, so you describe the app in
`struo.star`. This one has a library and an app that uses it. Save both files in an
empty directory:

`Sources/Hello/HelloApp.swift`:

```swift
import Core
import SwiftUI

@main
struct HelloApp: App {
    var body: some Scene {
        WindowGroup {
            Text(greeting())
                .padding()
        }
    }
}
```

`Sources/Core/Greeting.swift`:

```swift
public func greeting() -> String {
    "Hello from Linux!"
}
```

Describe them in a `struo.star` next to `Sources`:

```starlark
apple_library(
    name = "Core",
    srcs = ["Sources/Core/*.swift"],
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "device",
)

apple_application(
    name = "Hello",
    srcs = ["Sources/Hello/*.swift"],
    deps = ["Core"],
    bundle_id = "dev.struo.hello",
    minimum_os = "17.0",
    platform = "ios",
    sdk_variant = "device",
)
```

List the targets and build the app:

```sh
struo query targets
struo build Hello
```

```text
targets:
  Core (apple_library) [build]
  Hello (apple_application) [build, run, artifact]
```

The app is written to `.struo/out/Hello/Hello.app`. Build it again and Struo
reports a cache hit. `Hello` lists `run`, but that command works only on a Mac.

Both targets build for a device. Set `sdk_variant = "device"` on the app and on every library it uses. The default
is `"simulator"`, also on Linux. [Apple Apps and Libraries](/guide/graph/apple)
shows how to add libraries and dependencies.

These need a Mac: tests, simulators, Mac Catalyst, `swift_macro` targets, Intent
definitions, and [thinned
packages](/guide/graph/apple#create-a-device-specific-size-analysis-archive).

## Sign for a device

By default the app has a signature that an iPhone doesn't accept. To install it on
a device, add an Apple Development identity and a development provisioning profile
that includes the device:

```starlark
platform = "ios",
sdk_variant = "device",
minimum_os = "17.0",
bundle_id = "dev.struo.hello",
signing = "development",
signing_identity = "/secure/AppleDevelopment.p12",
signing_identity_password_file = "/secure/AppleDevelopment.password",
provisioning_profile = "/secure/Hello_Development.mobileprovision",
```

Keep these files outside the repository. Struo reads the identity and password
where they are and doesn't store them in the cache. See
[development signing](/reference/prelude/apple_application#development-signing)
for the accepted formats and the checks Struo makes.

Struo doesn't create identities or profiles, install the app on a device, or make
a build you can submit to the App Store. Use xtool or omarchy-apple-dev for those.

## Pin the SDK

Struo rebuilds when the SDK or a tool changes. To use one specific SDK, set
`xcode_developer_dir` on every Apple target to its `Developer` directory:

```starlark
xcode_developer_dir = "/home/me/.swiftpm/swift-sdks/darwin.artifactbundle/Developer",
```

After you change the Swift toolchain, install the matching SDK again, or run
`install-toolchain.sh --repair` from omarchy-apple-dev.

If you pass compiled Swift plugins with `binary_swift_plugins`, use Linux
executables.

## Local incremental Swift compilation

Struo can keep the Swift compiler's own state between builds, so that a small edit
to a large module compiles less. This is off by default. Turn it on in
`struo.star`:

```starlark
local_execution_state(enabled = True, max_size = "2GiB")
```

It applies to Swift-only modules in unoptimized builds, without explicit modules,
compiler plugins, or coverage. Other modules compile as before. For Xcode projects
on a Mac, see [Reuse Swift objects between edits](/guide/graph/apple/xcode#reuse-swift-objects-between-edits).
See [local execution state](/reference/manifest#local-execution-state) for
how the size limit works.

## Build on remote Linux workers

`struo build --remote` can run these builds on other Linux computers. Set up a
provider with [Remote Execution](/guide/infrastructure/remote-execution), and use a
worker image that has the Swift toolchain, the Darwin SDK, and `rcodesign`.

Then tell Struo where they are in the image. Add this to `struo.star` and
replace the values with yours:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "apple": {
                "schema_version": 1,
                "environment": "<worker image>",
                "os": "linux",
                "arch": "x86_64",
                "bin": "/opt/swift/usr/bin",
                "developer_dir": "/opt/darwin/Developer",
                "tools": "/opt/darwin/toolset/bin",
                "programs": {"rcodesign": "/usr/local/bin/rcodesign"},
                "sdks": {
                    "iphoneos": {
                        "sdk_path": "/opt/darwin/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk",
                        "resource_dir": "/opt/darwin/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift",
                    },
                },
            },
        },
    },
)
```

| Field | Meaning |
| --- | --- |
| `schema_version` | Always `1`. |
| `environment` | The same worker environment your execution provider uses. The build stops when they differ. |
| `os`, `arch` | `linux`, and `arm64` or `x86_64`. |
| `bin` | Directory with `swiftc` and `clang`. |
| `developer_dir` | The SDK's `Developer` directory. If a target sets `xcode_developer_dir`, it must have the same value. |
| `tools` | Directory with the SDK's linker and other build tools. |
| `sdks` | One table for each SDK you build for, such as `iphoneos` or `iphonesimulator`, with its `sdk_path` and `resource_dir`. |
| `sdks.<name>.plugins`, `sdks.<name>.plugin_server` | Optional. The SDK's Swift compiler plugins and the server that runs them. Set both or neither. |
| `sdks.<name>.profile_runtimes` | Optional. Paths of the profiling libraries, keyed by platform suffix such as `ios` or `iossim`. |
| `programs` | Paths of single tools. `rcodesign` is required to sign. Add `libtool`, `lipo`, or a resource tool such as `actool` when your targets need it. |
| `env` | Optional. Environment variables for the tools. Variables from your computer aren't passed on. |

All paths are absolute paths in the worker image. Leave `explicit_modules` off for
these builds.

### Send a workspace SDK through the cache

Use `workspace_sdk` only for a self-contained bundle you have permission to
upload, cache and use on the selected workers. **Struo sends the whole directory**,
including files the compiler never opens. Keep credentials and signing keys out
of it. Struo doesn't discover or copy your Mac's Xcode installation.

Replace the `apple` dictionary above with one like this:

```starlark
{
    "schema_version": 1,
    "environment": "<worker image>",
    "os": "linux",
    "arch": "x86_64",
    "bin": "/opt/swift/usr/bin",
    "workspace_sdk": "SDKs/Darwin",
}
```

Point `workspace_sdk` at the workspace-relative directory containing
`swift-sdk.json`, `Developer` and `toolset/bin`. This replaces `developer_dir`,
`tools` and `sdks`. Struo looks up the unversioned target triple (for example,
`arm64-apple-ios`) in `targetTriples`. Both `sdkRootPath` and `swiftResourcesPath`
must be relative to the bundle and resolve inside it. Replace external symlinks
with files before building. Leave `xcode_developer_dir` unset.

Put Linux executables such as `ld64.lld` and `rcodesign` in `toolset/bin`.
Omit `bin` to use compilers there too. You can still point `programs` at tools
installed in the worker image. Use a compiler compatible with the SDK's modules.

Run `struo build --remote` with the same target as before. The remote executor
fetches the bundle as part of the action's input tree. Changing any file in the
bundle invalidates the actions that take it as input, even for other platforms
in the same bundle. Use a separate bundle per platform to limit that cost.

## Target kinds

- [`apple_application`](/reference/prelude/apple_application)
- [`apple_library`](/reference/prelude/apple_library)
- [`apple_framework`](/reference/prelude/apple_framework)
- [`apple_executable`](/reference/prelude/apple_executable)

## Next steps

- [Apple Apps and Libraries](/guide/graph/apple): add libraries and
  dependencies, and choose settings by platform.
- [Use Struo in CI](/guide/ci): share builds between your Linux workers and your
  team.
- [Development signing](/reference/prelude/apple_application#development-signing):
  check which identities and profiles Struo accepts.
