# `react_native_android_application`

A `react_native_android_application` builds the Android app of a React Native project with the
project's own Gradle wrapper, and starts it on a device or emulator. Declare one for each
Android app. It needs Java, the Android SDK, and the NDK.

## Example

```starlark
react_native_android_application(
    name = "AppAndroid",
    srcs = ["package.json", "package-lock.json", "app.json", "android/**/*"],
    deps = ["./Dependencies", "./Autolinking", "./CodegenAndroid", "./AndroidBundle"],
    allow_network = True,
    application_id = "com.example.app",
    architectures = ["arm64-v8a"],
)
```

`struo build AppAndroid` builds the APK, and `struo run AppAndroid` installs and starts it. The
[React Native guide](/guide/graph/react-native) shows the whole project.

Print the complete starter, with its source files:

```sh
struo query example react_native_android_application react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `application_id` | string | yes |  | Android application ID |
| `native_root` | string | no | `android` | Package-relative directory of the Android project |
| `module` | string | no | `app` | Gradle module of the app |
| `configuration` | string | no | `debug` | Gradle build configuration, such as `debug` or `release` |
| `apk_path` | string | no | see below | Package-relative path of the APK that Gradle makes |
| `architectures` | list&lt;string&gt; | no | `[]` | Android architectures to build, such as `arm64-v8a` |
| `exclude_srcs` | list&lt;string&gt; | no | `[]` | More patterns to leave out when Struo copies the project |
| `launch_activity` | string | no | the launcher activity | Full name of the activity that `struo run` starts |
| `metro_port` | int | no | `8081` | Port of the Metro server that the device can reach |
| `node` | string | no | `node` | Node.js command |
| `java` | string | no | `java` | Java command that starts the Gradle wrapper |
| `adb` | string | no | `adb` | Android Debug Bridge command |
| `adb_serial` | string | no |  | Device to use. Set it when more than one is connected |
| `android_sdk` | string | no | `ANDROID_HOME` | Android SDK directory |
| `android_ndk` | string | no | `ANDROID_NDK_HOME` | Android NDK directory |
| `allow_network` | bool | no | `false` | Let Gradle download missing locked dependencies |
| `gradle_args` | list&lt;string&gt; | no | `[]` | More arguments for Gradle |

Struo expects the APK at
`android/app/build/outputs/apk/<configuration>/app-<configuration>.apk`. Set `apk_path` for
product flavors, another module, or an unsigned release. Gradle's own build directories are
never copied.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_dependency_set`, `react_native_codegen`, `react_native_autolinking`, `react_native_bundle` | React Native packages, generated sources, module discovery, and optional release bundles |

## Providers and verbs

The target emits `react_native_android_application`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `default`, `apk`, `logs` |  |
| `run` | `default` | `apk` |

## Build and run

Gradle does what it does without Struo, so Codegen, autolinking, CMake, Prefab, and Hermes work
as in the New Architecture. For a configuration other than debug, Struo copies the JavaScript
sources of the matching Android [`react_native_bundle`](/reference/prelude/react_native_bundle)
before the project's own Gradle bundling task runs.

`struo run` waits for the device, installs the app with the
[Android Debug Bridge](https://developer.android.com/tools/adb), forwards Metro's port, and
starts the app. It does this every time and caches none of it.
