# `apple_application`

An `apple_application` builds an application bundle for an Apple platform, signs it, and can launch
it. Declare one for each app or app extension. For an existing Xcode project, Struo creates these
targets through [`xcode_workspace`](/reference/prelude/xcode_workspace).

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

Print a complete starter, with its source files:

```sh
struo query example apple_application apple-application-minimal
struo query example apple_application apple-application-macos
struo query example apple_application apple-application-linux
struo query example apple_application native-mobile-shared-code-e2e
```

Building needs macOS with Xcode, or [Linux with Swift and xtool](#build-on-linux). `struo run` needs
macOS.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform for the application |
| `bundle_id` | string | yes |  | Application bundle identifier |
| `minimum_os` | string | no | `13.0` | Oldest version of the operating system to support |
| `explicit_modules` | bool | no | `false` | Find the Swift and Clang modules each file needs and cache them one by one. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) |
| `dependency_check` | string | no | `off` | `error` fails when code imports a module that isn't in `deps`. Needs `explicit_modules` (not configurable) |
| `target_sdk_version` | string | no | `minimum_os` | SDK version to compile for |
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
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link weakly |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | SDK dynamic libraries to link |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags. On macOS, use `-enable-batch-mode` to batch Swift compilation. `-disable-batch-mode` and whole-module optimization retain Swift's normal precedence. Struo does not generate a batch output map when you supply your own map, a response file, or `-save-temps`. |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang compiler flags for C, C++, Objective-C, and Objective-C++ sources |
| `per_source_clang_flags` | map&lt;string,string&gt; | no | `{}` | Clang flags by source path, each a list written as JSON |
| `per_source_language` | map&lt;string,string&gt; | no | `{}` | Clang language (`c`, `objective-c`, `c++`, or `objective-c++`) keyed by source path, overriding the language the file extension implies. Struo sets it for files whose type in an Xcode project differs from their extension |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions for both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories exported by the application target |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Private header search directories used while compiling the application |
| `private_headers` | list&lt;string&gt; | no | `[]` | Private header files required while compiling the application |
| `bridging_header` | string | no |  | Objective-C bridging header imported into Swift sources |
| `prefix_header` | string | no |  | Header included before every C, C++, and Objective-C source |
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
| `metal_library_name` | string | no | `"default"` | Name of the Metal library, without its extension |
| `metal_header_dirs` | list&lt;string&gt; | no | `[]` | Directories the `.metal` sources include headers from; their headers become compile inputs |
| `asset_symbols` | bool | no | `true` | Generate Swift asset symbols for the application's asset catalogs |
| `asset_symbol_extensions` | bool | no |  | Generate framework extensions for Swift asset symbols. Omission preserves the asset compiler's default; native Xcode projects resolve their own setting, disabled by default |
| `enable_testing` | bool | no | `false` | Compile Swift with testability enabled so hosted test bundles can use `@testable import` |
| `binary_swift_plugins` | list&lt;string&gt; | no | `[]` | Prebuilt Swift macro programs, each as `<executable>#<module>` (not configurable) |
| `project_quote_headers` | list&lt;string&gt; | no | `[]` | Headers that sources can include by file name alone, as `#include "Name.h"`. Relative to the workspace root (not configurable) |
| `project_quote_headers_clang_only` | bool | no | `false` | Offer those headers to Clang and not to Swift (not configurable) |

"Not configurable" means that the attribute doesn't accept `select()`. `_declared_deps` is set by Struo.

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
| `cacheable` | bool | Reuse the result while the inputs stay the same. Defaults to `false`, which runs the command on every build |

Set one of `script`, `argv`, or `tool`. Set `cacheable` to `true` only when
`inputs` and `outputs` list every file the command reads and writes. Otherwise a
build can reuse an outdated result. A command that edits the built application in
place must leave `cacheable` off, so that Struo keeps its changes.

Struo creates these entries for you from the script phases of an Xcode project.
See [native script phases](/guide/graph/apple/xcode#script-build-phases)
for mapped build settings and file-list variables.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_framework`, `apple_resource`, `apple_application`, `apple_swift_plugin`, `native_linkable`, `apple_generated_files` | Libraries, frameworks, resources, application extensions, native linkables, compiler plugins, or generated package files consumed by the app |
| `build_tools` | `apple_executable` | Host executables built before the app without being linked into it |
| `modulemap_products` | `apple_linkable` | Frameworks of an Xcode project whose module maps the compiler reads, without linking them |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

The application also gets the resource bundles of the libraries it uses, directly or through other
libraries. They go to the root of the bundle on iOS and to `Contents/Resources` on macOS. Struo compiles
interface files and Core Data models first, and signs each bundle before the application.

On macOS, an application that depends on a library using XCTest or Swift Testing compiles and links with
the platform's Developer search paths, where those frameworks are. Other dependencies don't add them.

## Providers

The target emits `apple_application`, `apple_bundle`, and `struo_artifact_info`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `default`, `bundle`, `dsyms` |  |
| `run` | `default` | `bundle` |
| `artifact` | `default`, `artifact` |  |

## Outputs

These are the locations for iOS, tvOS, watchOS, and visionOS:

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

On macOS they are `<product_name>.app/Contents/MacOS/<product_name>`,
`<product_name>.app/Contents/Info.plist`, `<product_name>.app/Contents/Frameworks`,
`<product_name>.app/Contents/Resources/*.bundle`, and
`<product_name>.app/Contents/_CodeSignature/CodeResources`. Compiled asset catalogs are in
`Contents/Resources`.

Struo adds `@executable_path/../Frameworks` to the linker's search paths on macOS. The `Info.plist` it
writes there has `LSMinimumSystemVersion` and no keys for iOS device families. `platform = "macosx"`
means the same as `"macos"`.

## What goes into the bundle

Struo writes an `Info.plist`, or completes the one in `info_plist`.

Asset catalogs compile for the platform and the device families in `families`,
with the `app_icon` and `accent_color` sets when they are named. The sets in
`alternate_app_icons`, or every app-icon set when `include_all_app_icons` is
set, compile as alternate icons, and the `Info.plist` lists them under
`CFBundleAlternateIcons` so the app can switch to them at runtime.

`.metal` files in `srcs` compile with the Metal toolchain of the installed Xcode
and link into `default.metallib` in the bundle's resources, which
`MTLDevice.makeDefaultLibrary()` and SwiftUI's `ShaderLibrary.default` load.

List only the frameworks the application imports itself. Struo embeds the frameworks those need too, each
one once, and signs them before it signs the application.

Before signing, Struo removes what an earlier build left in the bundle and this build no longer
declares, such as a deleted resource or an old provisioning profile. With `prepackage_actions` or
`postbuild_actions` it keeps such files, because your commands may have written them.

### Extensions and watchOS apps

With `application_extension = True`, the target builds an `.appex` bundle. Put the extension's
`NSExtension` entry in its `info_plist`. An application that lists the extension in `deps` gets a copy in
`PlugIns`, or `Contents/PlugIns` on macOS, before it is signed.

With `system_extension = True`, a macOS target builds a `.systemextension` bundle. The product name
defaults to the bundle identifier and has to match it. List the extension in both `deps` and
`system_extensions` of the application, which embeds it in `Contents/Library/SystemExtensions`. For an
Xcode project, Struo fills in the list from the copy phase. It doesn't use the project's Developer ID
identity or provisioning profile, and macOS doesn't normally activate a system extension that is signed
ad hoc.

List a watchOS app in both `deps` and `watch_applications` of the iOS application to embed it in
`Watch`. In `deps` alone it is built and not embedded. The iOS code is never compiled or linked against
it.

### Simulator entitlements

For the simulator, Struo puts the processed entitlements into the executable, in the
`__TEXT,__entitlements` and `__TEXT,__ents_der` sections, also when `entitlements` is unset. Xcode does
the same. The bundle is then signed without them. For a device, the entitlements go to code signing
instead.

Struo makes the `application-identifier` entitlement from `development_team` and the bundle identifier,
so that containers of application groups work in the simulator. `$(AppIdentifierPrefix)` and
`$(TeamIdentifierPrefix)` become the same team. Without `development_team`, the first is `FAKETEAMID.`
and the second is empty, as in Xcode.

The second section needs Xcode's encoder, so it depends on the machine that builds. A macOS worker can
write it also when you start the build on Linux. On Linux, Struo leaves out both sections when there is
no `entitlements` file, and the build fails when there is one.

## Running

`struo run` opens a macOS app on the Mac, and installs and opens an iOS app in a simulator. Add
`--visible` to open the Simulator window first.

Struo uses the best simulator that exists for the platform and has at least `minimum_os`. It prefers one
that is already running, then an iPhone over an iPad, then a newer device. `device_type` and
`os_version` narrow the choice. When none fits, Struo creates one named after its device and version, such
as `Struo iPhone 15 (iOS 26.5)`. Set `STRUO_APPLE_SIMULATOR_UDID` to use a specific simulator.

```starlark
platform = "ios",
device_type = "iPad Air 11-inch (M2)",
os_version = "18.2",
```

Each run writes a record and a log, and always opens the app again. Struo can't open an app on a
physical device.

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

Signing reads the identity and password files where they are. They are never copied into the cache or
uploaded for remote execution. Changing the identity signs again; changing only the password doesn't.
Development signing doesn't work with remote Apple workers, because the identity stays on your
computer.

Struo does not check that the profile lists the signing certificate, that the
profile is unexpired, or that it includes your device. Install the application on
the device to confirm all three.

## Distribution

`signing` accepts only `ad_hoc` and `development`. For Developer ID distribution,
sign and notarize a separate copy of the application outside Struo's cached
actions. Never sign or staple the cached application in place. See
[macOS applications and distribution](/guide/graph/apple#macos-applications-and-distribution)
for a runnable starter and a release workflow that keeps credentials isolated.

## Build on Linux

On Linux, Struo uses Swift, xtool's Darwin SDK, and `rcodesign`. Builds for iOS devices are ARM64, also
on an x86_64 computer. An app signed ad hoc has to be signed again before you can install it on a
device. [Development signing](#development-signing) gives one you can install. See
[Build iOS Applications on Linux](/guide/graph/apple/linux) for the setup and a starter.

## The `artifact` verb

The `artifact` verb packages the application as a ZIP, with symbolic links and the permission to run
programs kept. The artifact has one `product` member with a `bundle` payload, and
`dev.struo.apple-install.v1` describes the platform, SDK variant, architecture, bundle identifier, and
minimum version of the operating system.

On macOS, the artifact also has `dev.struo.apple-install.v2`. Its `spec.metadata_payload` names a
`once.apple_application.v1` document with these fields: `display_name`, `bundle_identifier`, `version`,
`build_version`, `mach_o_uuids`, `platform`, `sdk_variant`, `signing`, and `signature_verified`. Struo
checks the signature with `codesign --verify --deep --strict` and reads the UUIDs with `dwarfdump`.

When the application has an icon, `spec.icon_payload` names a PNG of at most 512 pixels. Struo takes it
from `CFBundleIconFile` on macOS, and elsewhere from the largest PNG in `CFBundleIcons` or
`CFBundleIcons~ipad`. Without one it uses the largest PNG in the `app_icon` set of `asset_catalogs`. It
skips PNGs that Xcode optimized, and files the build didn't declare.

Struo can publish the application after a build when it was built on macOS, for macOS or the simulator,
with an ad hoc signature, and the workspace allows it. See
[Artifacts](/guide/infrastructure/artifacts#publish-after-successful-builds). To install it on a device,
it has to be signed again with a provisioning profile.

## Hosted tests

A test bundle that runs inside this application gets its executable to link against, and everything
it needs to import the application's module: Swift modules, headers, generated compatibility
headers, frameworks, and module maps, also those of the bridging header. Set `enable_testing` to use
`@testable import`.
