# `apple_application`

Apple application bundle.

## Description

Builds an Apple application bundle with a generated `Info.plist` property-list
file, linked dependencies, embedded frameworks, and code signing (ad hoc by
default, or development signing for devices). An application can use Swift,
C, C++, Objective-C, or Objective-C++ sources. The `run`
verb builds the required bundle and launches it. Attributes whose names
contain `sdk` configure the
[Apple software development kit (SDK)](https://developer.apple.com/documentation/xcode)
used for the build.

Asset catalogs compile for the platform and the device families in `families`,
with the `app_icon` and `accent_color` sets when they are named. The sets in
`alternate_app_icons`, or every app-icon set when `include_all_app_icons` is
set, compile as alternate icons, and the `Info.plist` lists them under
`CFBundleAlternateIcons` so the app can switch to them at runtime.

`.metal` files in `srcs` compile with the Metal toolchain of the installed Xcode
and link into `default.metallib` in the bundle's resources, which
`MTLDevice.makeDefaultLibrary()` and SwiftUI's `ShaderLibrary.default` load.

Framework dependencies are transitive at runtime. Declare the framework the
application imports directly. Struo links the direct dynamic boundary, embeds
its complete framework closure, removes duplicate paths, signs every embedded
framework, and then signs the application.

Before signing, Struo removes files and directories that an earlier build left in
the bundle and the current build no longer declares, such as a deleted resource
or a provisioning profile from a previous development build, so the signature
seals only declared content. Targets with `prepackage_actions` or
`postbuild_actions` keep those leftovers, because their scripts may write
undeclared files into the bundle.

The `artifact` verb packages the completed application as a ZIP. The
provider adds `struo_artifact_info` with one `product` member and a `bundle`
payload. `dev.struo.apple-install.v1` describes the platform, SDK variant,
architecture, bundle identifier and minimum operating system. Packaging records
declared executable permissions and preserves symlinks.

On macOS, `dev.struo.apple-install.v2` also points to `bundle` and names a
`metadata` payload through `spec.metadata_payload`. Its
`once.apple_application.v1` document records `display_name`, `bundle_identifier`,
`version`, `build_version`, `mach_o_uuids`, `platform`, `sdk_variant`, `signing`
and `signature_verified`. The producer verifies the completed bundle with
`codesign --verify --deep --strict` and collects Mach-O UUIDs with `dwarfdump`.
When the application has an icon, an `icon` PNG payload is named through
`spec.icon_payload`. macOS applications convert the `CFBundleIconFile` `.icns`
with `sips`; other platforms use the largest PNG named by `CFBundleIcons` or
`CFBundleIcons~ipad`. Only files the build declares as part of the bundle count.
When the bundle names no usable icon, the largest PNG in the `app_icon` set of
`asset_catalogs` is used instead. Xcode-optimized CgBI PNGs are skipped. Icons
larger than 512 pixels are scaled down to 512. An application with none of these
publishes without an `icon` payload.

The v2 producer declaration approves automatic publication of the full closure
only for ad-hoc signed macOS and simulator applications exported on macOS.
Physical-device applications and Linux exports do not approve it. Builds do
not upload without separate workspace policy and local destination
authorization. See [Artifacts](/guide/infrastructure/artifacts#publish-after-successful-builds).
Device installation still requires provisioning and re-signing outside this flow.

macOS applications use the native `Contents` layout: executables in
`Contents/MacOS`, resources and dependency resource bundles in
`Contents/Resources`, and frameworks in `Contents/Frameworks`. The linker
includes `@executable_path/../Frameworks` automatically. Generated macOS
property lists use `LSMinimumSystemVersion` and omit iOS device-family keys.
The `macosx` platform alias uses the same layout. Other Apple platforms retain
their flat bundle layout.

With `application_extension = true`, the product uses an `.appex` wrapper.
Application-extension dependencies are copied into the host application's
`PlugIns` directory, or `Contents/PlugIns` on macOS, before host signing.
The extension's `info_plist` supplies its `NSExtension` metadata.

With `system_extension = true`, a macOS target builds a `.systemextension`
bundle with a normal executable entry point. The product name defaults to its
bundle identifier and must match it. A macOS host lists the extension in both
`deps` and `system_extensions` to embed it in `Contents/Library/SystemExtensions`
before host signing. The Xcode adapter derives this list from the host's copy
phase. Native discovery produces ad hoc builds; it does not import the
project's Developer ID identity or provisioning profile. An ad hoc signature
does not make a system extension eligible for normal macOS activation.

An iOS application can list direct watchOS app dependencies in
`watch_applications` to copy their complete bundles into `Watch` before host
signing. Declaring a watchOS app only in `deps` builds it without embedding it.
Neither an iOS application nor an iOS application extension uses a watchOS app
dependency as a compiler or linker input.

Linux builds use Swift, xtool's Darwin SDK, and `rcodesign`. iOS device builds
use ARM64 even on x86_64 Linux hosts. Ad-hoc signed output must be re-signed
before installation on a physical device; use [development
signing](#development-signing) to produce an installable build directly. The
`run` verb requires macOS. See [Build iOS Applications on
Linux](/guide/graph/apple/linux) for setup and a runnable starter.

## Attributes

`explicit_modules` is a boolean, defaulting to `false`, that enables
compiler-scanned, cacheable Swift and Clang module actions.
`dependency_check` accepts `"off"` (the default) or `"error"`; checking
requires explicit modules. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks)
for native propagation, dependency errors, and current limitations.
The resolver-owned `_declared_deps` metadata preserves declarations before
import inference and should not be authored manually.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform for the application |
| `bundle_id` | string | yes |  | Application bundle identifier |
| `minimum_os` | string | no | `13.0` | Minimum supported operating system version |
| `target_sdk_version` | string | no | `minimum_os` | Software development kit version used in the target triple |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`; ignored on macOS (not configurable) |
| `xcode_developer_dir` | string | no | active Xcode on macOS; registered `darwin` SDK on Linux | Xcode Developer directory on macOS or xtool Darwin SDK Developer directory on Linux |
| `families` | list&lt;string&gt; | no | `[]` | Supported device families written to `UIDeviceFamily`: iphone, ipad, tv, watch, vision, or mac. Defaults to the platform's family, with iphone for iOS |
| `device_type` | string | no |  | Simulator device type `struo run` uses, as listed by `xcrun simctl list devicetypes`, such as `iPad Air 11-inch (M2)`; see [Running](#running) |
| `os_version` | string | no |  | Simulator runtime version `struo run` uses, as listed by `xcrun simctl list runtimes`, such as `18.2`; see [Running](#running) |
| `product_name` | string | no | target name | Application product name (not configurable) |
| `module_name` | string | no | product name | Swift module name (not configurable) |
| `resources` | list&lt;string&gt; | no | `[]` | Resource files and directory roots placed in the application bundle |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Resource directory roots whose own basename is preserved inside the application bundle |
| `asset_catalogs` | list&lt;string&gt; | no | `[]` | Asset catalog paths compiled into the application bundle |
| `info_plist` | string | no |  | Info.plist template path |
| `info_plist_substitutions` | map&lt;string,string&gt; | no | `{}` | Values substituted into the generated Info.plist |
| `info_plist_entries` | map&lt;string,string&gt; | no | `{}` | Info.plist keys, each a JSON value: a string, boolean, number, array, or object. They are merged into the generated or `info_plist` property list: a scalar replaces the existing value, an array appends missing items, and an object merges one level deep |
| `build_version` | string | no |  | `CFBundleVersion`. Replaces the `info_plist` value when set. A generated Info.plist uses `1` when unset and omits the key when empty |
| `short_version_string` | string | no |  | `CFBundleShortVersionString`. Replaces the `info_plist` value when set. A generated Info.plist uses `1.0` when unset and omits the key when empty |
| `entitlements` | string | no |  | Entitlements plist path |
| `entitlements_substitutions` | map&lt;string,string&gt; | no | `{}` | Build-setting values substituted into `$(NAME)` or `${NAME}` placeholders before signing |
| `development_team` | string | no |  | Apple development team identifier used to derive simulator application identity; with `signing = "development"` it must match the provisioning profile team |
| `provisioning_profile` | string | no |  | Development provisioning profile path (`.mobileprovision`, or `.provisionprofile` on macOS) for `signing = "development"` |
| `signing_identity` | string | no |  | Development identity: a `.p12`, `.pfx`, or PEM file holding the certificate and private key, or on macOS a keychain identity name or SHA-1 fingerprint |
| `signing_identity_password_file` | string | no |  | File holding the password of a `.p12` or `.pfx` `signing_identity`, required for those identities |
| `signing` | string | no | `ad_hoc` | `ad_hoc`, or `development` to sign a device build with `signing_identity` and `provisioning_profile` |
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | Apple software development kit frameworks linked by name |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | Apple software development kit frameworks linked weakly |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | Apple software development kit dynamic libraries linked by name |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags. On macOS, use `-enable-batch-mode` to batch Swift compilation. `-disable-batch-mode` and whole-module optimization retain Swift's normal precedence. Struo does not generate a batch output map when you supply your own map, a response file, or `-save-temps`. |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang compiler flags for C, C++, Objective-C, and Objective-C++ sources |
| `per_source_clang_flags` | map&lt;string,string&gt; | no | `{}` | JSON-encoded Clang compiler flag lists keyed by source path |
| `per_source_language` | map&lt;string,string&gt; | no | `{}` | Clang language (`c`, `objective-c`, `c++`, or `objective-c++`) keyed by source path, overriding the language the file extension implies. Xcode adapters use this for files whose explicit file type differs from their extension |
| `defines` | list&lt;string&gt; | no | `[]` | Compatibility conditions passed to both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift conditional compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | C-family preprocessor definitions |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories exported by the application target |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Private header search directories used while compiling the application |
| `private_headers` | list&lt;string&gt; | no | `[]` | Private header files required while compiling the application |
| `bridging_header` | string | no |  | Objective-C bridging header imported into Swift sources |
| `prefix_header` | string | no |  | Prefix header included before every C-family source |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled into the application. See [build action format](#build-action-format) |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after linking and before resources are processed, in order. See [build action format](#build-action-format) |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the application is assembled and before it is signed, in order. See [build action format](#build-action-format) |
| `application_extension` | bool | no | `false` | Build an `.appex` bundle entered through `NSExtensionMain` and compiled against the app-extension-safe interface |
| `system_extension` | bool | no | `false` | Build a macOS `.systemextension` bundle with a normal executable entry point |
| `system_extensions` | list&lt;string&gt; | no | `[]` | Direct system extension dependencies to embed in the macOS application's `Contents/Library/SystemExtensions` directory |
| `watch_applications` | list&lt;string&gt; | no | `[]` | Direct watchOS app dependencies to embed in the iOS application's `Watch` directory |
| `app_icon` | string | no |  | Asset catalog app-icon set name compiled into the application icon |
| `accent_color` | string | no |  | Asset catalog color set name used as the application's global accent color |
| `alternate_app_icons` | list&lt;string&gt; | no | `[]` | Asset catalog app-icon set names compiled as alternate application icons |
| `include_all_app_icons` | bool | no | `false` | Compile every app-icon set in the asset catalogs, using the sets other than `app_icon` as alternate icons |
| `metal_flags` | list&lt;string&gt; | no | `[]` | Metal compiler flags applied to every `.metal` source |
| `metal_library_name` | string | no | `"default"` | Base name of the Metal library compiled from the `.metal` sources |
| `metal_header_dirs` | list&lt;string&gt; | no | `[]` | Directories the `.metal` sources include headers from; their headers become compile inputs |
| `asset_symbols` | bool | no | `true` | Generate Swift asset symbols for the application's asset catalogs |
| `asset_symbol_extensions` | bool | no |  | Generate framework extensions for Swift asset symbols. Omission preserves the asset compiler's default; native Xcode projects resolve their own setting, disabled by default |
| `enable_testing` | bool | no | `false` | Compile Swift with testability enabled so hosted test bundles can use `@testable import` |

For simulator applications, processed platform entitlements are embedded in the executable's `__TEXT,__entitlements` and `__TEXT,__ents_der` sections, even when `entitlements` is unset, as Xcode does. Struo derives the `application-identifier` entitlement from `development_team` and the bundle identifier so application-group containers work in the simulator, and expands `$(AppIdentifierPrefix)` and `$(TeamIdentifierPrefix)` to the same team. Without `development_team`, Struo follows Xcode: the application identifier prefix is `FAKETEAMID.` and the team identifier prefix is empty. The bundle is then signed without those platform entitlements, matching Swift Build and the Apple Bazel rules. The selected Apple execution platform decides whether Struo can encode the DER section; committed macOS Xcode facts select macOS even when the client runs on Linux. Linux execution lacks Xcode's entitlement encoder, so without an `entitlements` file Struo omits both sections there, and with one on a Linux worker the build fails with an unsupported DER entitlement processing error. Device applications pass the processed entitlement file to code signing instead.

### Build action format

Each entry of `prebuild_actions`, `prepackage_actions`, and `postbuild_actions`
is a string that holds one JSON object. This one generates a Swift file before
compilation:

```starlark
prebuild_actions = [
    "{\n  \"name\": \"Generate version\",\n  \"script\": \"sh Scripts/version.sh .struo/out/App/Version.swift\",\n  \"inputs\": [\"Scripts/version.sh\", \"VERSION\"],\n  \"outputs\": [\".struo/out/App/Version.swift\"],\n  \"cacheable\": true\n}\n",
],
```

| Key | Type | Description |
| --- | --- | --- |
| `name` | string | Name shown while the command runs |
| `script` | string | Shell script to run |
| `shell` | string | Shell for `script`, as a name or a path. Defaults to `sh` |
| `argv` | list | Program and arguments to run without a shell |
| `tool` | string | `momc`, `intentbuilderc`, or `xcstringstool` from the selected Xcode |
| `args` | list | Arguments for `tool` |
| `env` | object | Environment variables |
| `inputs` | list | Files the command reads, relative to the workspace root |
| `outputs` | list | Files the command writes, relative to the workspace root |
| `cwd` | string | Working directory, relative to the workspace root. Defaults to the workspace root |
| `cacheable` | boolean | Reuse the result while the inputs stay the same. Defaults to `false`, which runs the command on every build |

Set one of `script`, `argv`, or `tool`. Set `cacheable` to `true` only when
`inputs` and `outputs` list every file the command reads and writes. Otherwise a
build can reuse an outdated result. A command that edits the built application in
place must leave `cacheable` off, so that Struo keeps its changes.

Struo creates these entries for you from the script phases of an Xcode project.
See [native script phases](/docs/guide/graph/apple/xcode#script-build-phases)
for mapped build settings and file-list variables.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_framework`, `apple_resource`, `apple_application`, `apple_swift_plugin`, `native_linkable`, `apple_generated_files` | Libraries, frameworks, resources, application extensions, native linkables, compiler plugins, or generated package files consumed by the app |
| `build_tools` | `apple_executable` | Host executables built before the app without being linked into it |

Transitive library resource bundles are embedded at the application root on
iOS and in `Contents/Resources` on macOS.
Interface files and managed object models are compiled before each resource
bundle and the outer application are signed.

On macOS, dependency providers that require XCTest or Swift Testing retain the
selected platform's Developer search paths in application compilation, separate
module emission, and linking. Unrelated dependencies do not add testing paths.

## Providers

The target emits `apple_application` and `apple_bundle`. Hosted test bundles
also receive the application's transitive Swift module directories and exact
module artifacts, header search directories, generated compatibility headers,
framework inputs, and virtual file-system overlays. This keeps an application's
bridging-header environment intact when the test compiler imports its testable
module.
The application provider also exposes its executable so a hosted test bundle
can use it as the linker's bundle loader.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `default`, `bundle`, `dsyms` |  |
| `run` | `default` | `bundle` |
| `artifact` | `default`, `artifact` |  |

## Outputs

| Output | Location |
| --- | --- |
| Application bundle | `.struo/out/<target>/<product_name>.app` |
| Executable | `.struo/out/<target>/<product_name>.app/<product_name>` |
| Testable Swift module | `.struo/out/<target>/<module_name>.swiftmodule` when `enable_testing` is set |
| Swift compatibility header | `.struo/out/<target>/<module_name>-Swift.h` for mixed Swift and Objective-C targets |
| Property list | `.struo/out/<target>/<product_name>.app/Info.plist` |
| Embedded frameworks | `.struo/out/<target>/<product_name>.app/Frameworks` when the target depends on frameworks |
| Embedded resource bundles | `.struo/out/<target>/<product_name>.app/*.bundle` when dependencies propagate resources |
| Code signature | `.struo/out/<target>/<product_name>.app/_CodeSignature/CodeResources` |
| Run record | `.struo/out/<target>/run/run.json` after `struo run` |
| Run log | `.struo/out/<target>/run/run.log` after `struo run` |

The executable, property list, framework, resource bundle, and signature
locations above describe flat bundles. On macOS their respective paths are
`<product_name>.app/Contents/MacOS/<product_name>`,
`<product_name>.app/Contents/Info.plist`,
`<product_name>.app/Contents/Frameworks`,
`<product_name>.app/Contents/Resources/*.bundle`, and
`<product_name>.app/Contents/_CodeSignature/CodeResources`. Compiled asset
catalogs also live in `Contents/Resources`.

## Running

`struo run` launches macOS apps with the host app launcher and iOS
simulator apps with `simctl` boot, install, and launch. Pass
`struo run --visible` to also open Simulator for the selected simulator
before installing and launching the app.

`struo run` picks a simulator the way the Apple Bazel rules' `bazel run`
does. It uses the best simulator that already exists for the platform: its
runtime must be at least `minimum_os`, a booted simulator beats a shut-down
one, an iPhone beats an iPad, and a newer device type beats an older one.
`device_type` and `os_version` narrow the choice to that device type and
runtime. When no simulator fits, Struo creates one the way `struo test` does,
named after its device type and runtime, such as `Struo iPhone 15 (iOS 26.5)`.
Set `STRUO_APPLE_SIMULATOR_UDID` to run on a specific simulator instead.

```starlark
platform = "ios",
device_type = "iPad Air 11-inch (M2)",
os_version = "18.2",
```

Each run writes a run record and log under the target's output directory.
Repeated runs launch the application again rather than replaying an
action-cache hit. Physical-device launch is unsupported.

## Development signing

`signing = "development"` signs a device build (`sdk_variant = "device"`, or
macOS) so it can be installed on a registered device:

```starlark
platform = "ios",
sdk_variant = "device",
bundle_id = "dev.struo.Hello",
entitlements = "Hello.entitlements",
signing = "development",
signing_identity = "/secure/AppleDevelopment.p12",
signing_identity_password_file = "/secure/AppleDevelopment.password",
provisioning_profile = "/secure/Hello_Development.mobileprovision",
```

Struo reads the provisioning profile during analysis and:

- checks that its team matches `development_team` when set, that its platform
  matches, and that its application identifier, wildcards included, covers
  `bundle_id`;
- derives `application-identifier`, `com.apple.developer.team-identifier`,
  and `get-task-allow` from it, replacing `$(AppIdentifierPrefix)` and
  `$(TeamIdentifierPrefix)` in `entitlements`;
- rejects requested entitlements the profile does not grant, including values
  outside its wildcards. On macOS, sandbox and hardened runtime entitlements
  (`com.apple.security.*`) are not provisioned, so those absent from the
  profile are signed as requested;
- embeds it as `embedded.mobileprovision` (`Contents/embedded.provisionprofile`
  on macOS) before the bundle is sealed.

Embedded frameworks and resource bundles are signed with the same identity
before the application. Application extension dependencies sign themselves,
so give each extension its own `signing` attributes and profile; a development
signed application rejects an ad hoc signed extension.

A `.p12`, `.pfx`, or `.pem` identity is signed with
[rcodesign](https://github.com/indygreg/apple-platform-rs), which must be on
`PATH`, on Linux and macOS alike. A value containing `/` without one of those
extensions is read as a PEM file. A PEM file must hold both the certificate and
the private key. A `.p12` or `.pfx` identity requires
`signing_identity_password_file`; point it at an empty file for a key exported
without a password. PKCS #12 files exported with legacy encryption, as Keychain
Access does, are supported; rcodesign rejects files that use newer OpenSSL 3
defaults with an "incorrect password" error.

On macOS, any other value is a keychain identity name or SHA-1 fingerprint.
Struo resolves it with `security find-identity` during analysis and signs with
`codesign` using the resolved fingerprint, which also keys the cache, so a
renewed certificate with the same name re-signs. An unknown or ambiguous name
fails with the available identities and their fingerprints.

Identity and password files are read in place by the signing actions. They are
never action inputs, outputs, arguments by content, or environment values, so
they are not copied into the action cache or uploaded for remote execution.
The identity file's digest partitions the signing actions' cache keys, so
switching identities re-signs; the password is excluded from cache identity.
Development signing is unavailable with Apple workers, because the identity
stays on the analysis host.

Struo does not check that the profile lists the signing certificate, that the
profile is unexpired, or that it includes your device. Install the application on
the device to confirm all three.

## Distribution

`signing` accepts only `ad_hoc` and `development`. For Developer ID distribution,
sign and notarize a separate copy of the application outside Struo's cached
actions. Never sign or staple the cached application in place. See
[macOS applications and distribution](/guide/graph/apple#macos-applications-and-distribution)
for a runnable starter and a release workflow that keeps credentials isolated.

## Example

```starlark
apple_application(
    name = "Hello",
    srcs = ["Sources/**/*.swift"],
    platform = "ios",
    bundle_id = "dev.struo.Hello",
    minimum_os = "17.0",
    families = ["iphone"],
)
```
