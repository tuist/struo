# `android_binary`

An `android_binary` builds an Android app as an APK. Declare one for each app, and one for
each package of device tests. Struo doesn't create it from a Gradle project.

## Example

```starlark
android_resource(
    name = "HelloResources",
    package = "dev.struo.hello",
    manifest = "ResourcesManifest.xml",
    resource_files = ["res/**"],
    min_sdk_version = 23,
)

android_library(
    name = "Greeting",
    srcs = ["src/**/*.java"],
    deps = ["./HelloResources"],
    namespace = "dev.struo.greeting",
    manifest = "LibraryManifest.xml",
    resource_files = [],
    min_sdk_version = 23,
)

android_binary(
    name = "Hello",
    srcs = ["src/**/*.kt"],
    deps = ["./Greeting"],
    application_id = "dev.struo.hello",
    manifest = "AndroidManifest.xml",
    resource_files = [],
    min_sdk_version = 23,
    version_code = 1,
    version_name = "1.0",
)
```

Print a complete starter, with its source files:

```sh
struo query example android_binary android-binary-minimal
struo query example android_binary native-mobile-shared-code-e2e
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `application_id` | string | yes |  | Android application id |
| `manifest` | string | no | `AndroidManifest.xml` | Package-relative Android manifest. When it is missing or has no `package` attribute, the package comes from `namespace` or `application_id`, as in the Android Gradle plugin |
| `resource_files` | list&lt;string&gt; | no | files under `res` | Android resource file glob patterns |
| `resource_dirs` | list&lt;string&gt; | no | `["res"]` | Resource roots passed to `aapt2 compile` |
| `assets` | list&lt;string&gt; | no | `[]` | Android asset file glob patterns |
| `asset_dirs` | list&lt;string&gt; | no | `["assets"]` | Asset roots packaged into the APK |
| `assets_dir` | string | no |  | One asset root, as another way to write `asset_dirs` |
| `namespace` | string | no | `application_id` | Java package for generated R classes |
| `custom_package` | string | no |  | Java package for generated R classes, as in Bazel. Used instead of `namespace` when both are set |
| `compile_sdk` | int | no | highest installed | Android SDK API level used for android.jar. `37` uses the installed `android-37.0` platform when `android-37` is not installed |
| `min_sdk_version` | int | no | `23` | Minimum Android API level |
| `target_sdk_version` | int | no | `compile_sdk` | Target Android API level |
| `version_code` | int | no | `1` | APK versionCode passed to `aapt2` |
| `version_name` | string | no | `1.0` | APK versionName passed to `aapt2` |
| `signing` | string | no | `debug` | `debug` for debug signing or `none` for unsigned output |
| `debug_keystore` | string | no | local debug keystore | Optional package-relative debug keystore |
| `debug_keystore_password` | string | no | `android` | Fixed public debug signing password |
| `debug_key_alias` | string | no | `androiddebugkey` | Key alias for debug signing only |
| `adb` | string | no | SDK platform-tools | Override adb path for `run` |
| `adb_serial` | string | no |  | Device serial passed to `adb -s` |
| `emulator` | string | no | emulator of the Android SDK | Path of the emulator that `struo run --visible` starts |
| `emulator_device` | string | no |  | Android Virtual Device name started by `struo run --visible` |
| `launch_activity` | string | no | launcher intent | Activity component launched by `struo run` |
| `instruments` | target | no |  | Application target this package instruments when used by `android_instrumentation_test` |
| `build_tools_version` | string | no | highest installed | Android SDK build-tools version |
| `android_sdk` | string | no | env | Android SDK root, otherwise `ANDROID_HOME` or `ANDROID_SDK_ROOT` |
| `java_language_level` | string | no | `17` | Java source and target level passed to `javac` |
| `javac_opts` | list&lt;string&gt; | no | `[]` | Additional `javac` flags |
| `javacopts` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for additional `javac` flags |
| `kotlinc_opts` | list&lt;string&gt; | no | `[]` | Additional `kotlinc` flags |
| `source_sets` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Kotlin Multiplatform source set name, such as `commonMain`, to Kotlin source patterns, each compiled as its own fragment. Kotlin sources in `srcs` form the Android fragment, which refines every source set |
| `source_set_depends_on` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Source set name to the source sets it depends on |
| `dexopts` | list&lt;string&gt; | no | `[]` | Additional `d8` flags |

To use another copy of a tool than the one Struo finds, set its path in `javac`, `jar`,
`java`, `java_home`, `kotlinc`, `kotlin_home`, `kotlin_stdlib`, `aapt2`, `d8`,
`apksigner`, or `zipalign`. All are strings and optional.

Declared but unsupported attributes: `densities`, `enable_data_binding`,
`manifest_values`, `native_target`, `nocompress_extensions`, `proguard_specs`,
`resource_configuration_filters`, and `startup_profiles`. Setting one stops the build, even to its default.
Write final values in the manifest instead of placeholders, and keep
building the app with Gradle if it needs data binding, code shrinking, resource
filtering, or split APKs.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `android_library`, `android_resource`, `android_native_library`, `java_library` | Android and Java libraries, resources, and native shared libraries packaged into the APK |

## Providers

The target emits `android_application`, `android_apk` and `struo_artifact_info`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `default`, `apk`, `dex`, `resources` |  |
| `run` | `default` | `apk` |
| `artifact` | `default` |  |

## Outputs

| Output | Location |
| --- | --- |
| APK | `.struo/out/<target>/<name>.apk` |
| Debug keystore | `.struo/out/<target>/debug.keystore` when `debug_keystore` is set |
| Unsigned APK | `.struo/out/<target>/unsigned.apk` |
| Dex directory | `.struo/out/<target>/dex` |
| Linked resource package | `.struo/out/<target>/resources.apk` |

Native library deps are copied into the unsigned APK under
`lib/<abi>/<library>`. Providers such as
[`swift_android_library`](/reference/prelude/swift_android_library) and
[`rust_mobile_library`](/reference/prelude/rust_mobile_library) emit the
required `android_native_libraries` records.

## How the APK is built

Struo links the resources with `aapt2` and compiles the sources with `javac` and
`kotlinc`. It turns the resulting classes into Android bytecode with `d8`, adds the native
libraries, aligns the package with `zipalign`, and signs it with a debug key by default.

## Signing

With `signing = "debug"`, Struo signs with `debug_keystore`, or else with `ANDROID_DEBUG_KEYSTORE` or
`~/.android/debug.keystore`. Struo has no debug key of its own, so one of these has to exist. Changing the
key signs the APK again.

`debug_keystore_password` has to stay `android`. Other passwords aren't supported, because Struo doesn't
treat the arguments of a command as secret. `signing = "none"` leaves the APK unsigned after `zipalign`.
Struo can't sign for release.

## Running

`struo run` builds the APK, waits for a device, installs the app with `adb install -r -d`, and launches
it.

With `struo run --visible` and `emulator_device` set, Struo starts that Android Virtual Device first.
Without `emulator_device`, it uses the device or emulator that is already connected.

Without `launch_activity`, Struo asks the device for the launcher activity and starts it. You can set
`launch_activity` to `package/.Activity`, `package/FullyQualifiedActivity`, or only the name of an
activity, which Struo combines with `application_id`.

Set `adb_serial` when more than one Android device or emulator is connected.

## Instrumentation

Set `instruments` on an `android_binary` test package to identify the app
under test. Then declare an
[`android_instrumentation_test`](/reference/prelude/android_instrumentation_test)
target that depends on both the app and the test package. The test target
installs both packages on a device or emulator and runs `am instrument`.

For Java and Kotlin tests that do not need a device, use
[`android_local_test`](/reference/prelude/android_local_test).

## Artifacts

The `artifact` verb exports one `product` member with `apk` and `metadata`
payloads, plus an `icon` payload when the APK has a PNG launcher icon.
`dev.struo.android-install.v1` points to `apk`, names `metadata` through
`spec.metadata_payload` and names `icon` through `spec.icon_payload`. The
`once.android_application.v1` metadata records `display_name`,
`application_id`, `version_code`, `version_name`, `minimum_sdk`,
`certificate_sha256` and `signature_verified`. The display name, package
identity and minimum SDK come from `aapt2 dump badging`; `display_name` is the
default application label, or empty when the APK has none. The `icon` payload
is the highest-density PNG application icon in the APK that is at most one
mebibyte. Adaptive and other XML icons without a PNG fallback produce no `icon`
payload. Signed APK certificates
come from `apksigner verify --print-certs`.

Struo publishes the APK after a build only when it is signed with a debug key and sets no
`instruments`, and only when the workspace allows it, as described in
[Artifacts](/guide/infrastructure/artifacts#publish-after-successful-builds).

## The same target in other tools

- [`android_binary` in Bazel's rules_android](https://bazelbuild.github.io/rules_android/#android_binary)
- [`android_binary` in Buck2](https://buck2.build/docs/prelude/rules/android/android_binary/)
- [`com.android.application` in the Android Gradle plugin](https://developer.android.com/build/configure-app-module)
