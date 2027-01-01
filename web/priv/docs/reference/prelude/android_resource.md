# `android_resource`

An `android_resource` compiles Android resources and carries assets to the apps and libraries
that depend on it. Declare one for a `res/` or `assets/` directory that several targets share.

## Example

```starlark
android_resource(
    name = "SharedResources",
    package = "dev.struo.shared",
    manifest = "AndroidManifest.xml",
    resource_files = ["res/**"],
    min_sdk_version = 23,
)
```

Print the complete starter, with its source files:

```sh
struo query example android_resource android-resource-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `AndroidManifest.xml` | Package-relative Android manifest |
| `resource_files` | list&lt;string&gt; | no | files under `res` | Android resource file glob patterns |
| `resource_dirs` | list&lt;string&gt; | no | `["res"]` | Resource roots passed to `aapt2 compile` |
| `assets` | list&lt;string&gt; | no | `[]` | Android asset file glob patterns |
| `asset_dirs` | list&lt;string&gt; | no | `["assets"]` | Asset roots propagated to Android package targets |
| `assets_dir` | string | no |  | One asset root, as another way to write `asset_dirs` |
| `package` | string | no |  | Java package for generated R classes when `namespace` and `custom_package` are unset |
| `namespace` | string | no |  | Java package for generated R classes |
| `custom_package` | string | no |  | Java package for generated R classes, as in Bazel. Used instead of `namespace` when both are set |
| `compile_sdk` | int | no | highest installed | Android SDK API level used for android.jar |
| `min_sdk_version` | int | no | `23` | Minimum Android API level |
| `target_sdk_version` | int | no | `compile_sdk` | Target Android API level |
| `build_tools_version` | string | no | highest installed | Android SDK build-tools version |
| `android_sdk` | string | no | env | Android SDK root, otherwise `ANDROID_HOME` or `ANDROID_SDK_ROOT` |
| `aapt2` | string | no | SDK build-tools | Override `aapt2` path |
| `javac` | string | no | host PATH | Override `javac` path |
| `java` | string | no | host PATH | Override Java runtime path |
| `java_home` | string | no | env | Override `JAVA_HOME` passed to Android SDK tools |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `android_resource` | Android resources merged into this resource package |

## Providers

The target emits `android_resource`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `resources` |

## Outputs

| Output | Location |
| --- | --- |
| Static resource package | `.struo/out/<target>/resources.apk` |
| R source directory | `.struo/out/<target>/generated/r` |
| R text symbols | `.struo/out/<target>/R.txt` |

## The same target in other tools

- [`resource_files` of `android_library` in Bazel's rules_android](https://bazelbuild.github.io/rules_android/#android_library)
- [`android_resource` in Buck2](https://buck2.build/docs/prelude/rules/android/android_resource/)
- [Source sets in the Android Gradle plugin](https://developer.android.com/build/build-variants#sourcesets)
