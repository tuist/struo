# Android Apps and Libraries

Build, run, and test an Android app with Struo, and skip the parts that haven't
changed. You describe the app in `struo.star`, with Java or Kotlin sources.

Struo can't read an Android Gradle project. If you have one, you can describe
part of it by hand and keep Gradle for the rest. See
[Use Struo next to Gradle](#use-struo-next-to-gradle).

## Prerequisites

You need the Android SDK and a Java Development Kit (JDK), version 17 or later.
You don't need a Mac or Docker.

- Install the [Android command-line tools](https://developer.android.com/tools),
  then a platform and the build tools:

  ```sh
  sdkmanager "platform-tools" "platforms;android-35" "build-tools;35.0.0"
  ```

- Set `ANDROID_HOME` to the SDK directory and `JAVA_HOME` to the JDK.
- Install [`kotlinc`](https://kotlinlang.org/docs/command-line.html) if any of
  your code is Kotlin. The starter below needs it.
- Check that `~/.android/debug.keystore` exists. Struo signs debug builds with it.
  Android Studio creates it the first time you build an app, or you can create it
  with `keytool`:

  ```sh
  keytool -genkeypair -keystore ~/.android/debug.keystore -storepass android \
    -keypass android -alias androiddebugkey -keyalg RSA -validity 10000 \
    -dname "CN=Android Debug,O=Android,C=US"
  ```

To run the app, you also need a connected device or a running emulator.

## Declare targets

### Declare one application graph

Copy the starter app into an empty directory and list its
[targets](/guide/concepts#target):

```sh
struo edit materialize-example android_binary android-binary-minimal
struo query targets
```

```text
targets:
  apps/hello/HelloResources (android_resource) [build]
  apps/hello/Greeting (android_library) [build]
  apps/hello/Hello (android_binary) [build, run, artifact]
```

A target's full name is its directory followed by its `name`. The words in
brackets are the commands it accepts. The targets come from
`struo.star`:

```starlark
def apps_hello():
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

directory("apps/hello", apps_hello)
```

`deps` connects them: the app uses the library, and the library uses the
resources. `./Greeting` means the target `Greeting` in the same directory. Put
launcher activities and other app settings in `AndroidManifest.xml`.

### Build and run

```sh
struo build apps/hello/Hello
struo run apps/hello/Hello
```

The app is written to `.struo/out/apps/hello/Hello/Hello.apk`. Build it again
without changing anything and Struo reports a cache hit.

`struo run` waits for a device, installs the app, and opens it, every time you
call it. Two settings on the `android_binary` help when it can't choose:

- `adb_serial` names the device when several are connected.
- `launch_activity` names the activity when the manifest has no single launcher.

To have Struo start an emulator for you, set `emulator_device` to the name of an
Android Virtual Device and add `--visible`:

```sh
struo run --visible apps/hello/Hello
```

### Add a local test

Local tests run on your computer, without a device. Create
`apps/hello/tests/GreetingTest.kt`:

```kotlin
package dev.struo.greeting

class GreetingTest {
    fun testMessage() {
        check(Greeting.message("Hello") == "Hello from Java")
    }
}
```

Add a target to the `apps_hello` function in `struo.star`:

```starlark
    android_local_test(
        name = "GreetingTests",
        srcs = ["tests/**/*.kt"],
        deps = ["./Greeting"],
    )
```

Run one test target by name, or every test in the workspace:

```sh
struo test apps/hello/GreetingTests
struo test
```

Struo runs methods whose names start with `test`. To use JUnit instead, set
`test_framework` to `"junit4"` or `"junit5"` and add the JUnit libraries as
[prebuilt archives](/guide/graph/kotlin#import-prebuilt-java-archives). JUnit 4
mode also runs `@Before`, rules, and runners such as Robolectric. The
[`android_local_test` reference](/reference/prelude/android_local_test) lists what
each one needs.

### Test on a device

Use [`android_instrumentation_test`](/reference/prelude/android_instrumentation_test)
for tests that need Android itself. It installs your app and a test app on the
connected device, and runs every time because the result depends on the device.

## Manage dependencies

An app can use libraries written in other languages. Add them to its `deps`:

- [`rust_mobile_library`](/reference/prelude/rust_mobile_library) for Rust code.
- [`swift_android_library`](/reference/prelude/swift_android_library) for Swift
  code.

Both need the [Android NDK](https://developer.android.com/ndk). Set
`ANDROID_NDK_HOME` to its directory. Get the app building without them first, so
that a problem with the native tools is easy to recognize.

## Choose SDK versions and signing

Struo uses the newest platform and build tools you have installed. To make every
computer use the same ones, set them on each Android target:

```starlark
compile_sdk = 35,
build_tools_version = "35.0.0",
```

Struo signs with your debug key by default. Set `signing = "none"` for an unsigned
APK. It can't sign for release, so build an unsigned APK and sign it with
`apksigner` in your release job. Don't put release keys in the workspace.

## Choose values by configuration

Use `select` when a setting depends on the build configuration:

```starlark
javac_opts = select({"android": ["-Xlint:deprecation"], "default": []}),
```

You can select on `android`, `debug`, `default`, and the platform versions, such as
`compile_sdk_35` and `min_sdk_23`. `compile_sdk` and `min_sdk_version` can't use
`select` themselves. See [Configurations](/guide/graph/configuration) to
change the configuration from the command line.

## Use Struo next to Gradle

When Struo finds a Gradle build that uses an Android or Kotlin plugin, commands
such as `struo query targets` stop with an error about unsupported plugins. Tell
Struo to ignore the Gradle files in `struo.star`:

```starlark
workspace(exclude = ["build.gradle", "build.gradle.kts"])
```

Then describe one library or app at a time, starting with one that has few
dependencies. Struo doesn't support data binding, annotation processors, or code
shrinking, so leave modules that need them in Gradle. If you set an option Struo
doesn't support, the build fails and names it.

## Target kinds

- [`android_binary`](/reference/prelude/android_binary)
- [`android_library`](/reference/prelude/android_library)
- [`android_resource`](/reference/prelude/android_resource)
- [`android_local_test`](/reference/prelude/android_local_test)
- [`android_instrumentation_test`](/reference/prelude/android_instrumentation_test)

## Next steps

- [Kotlin](/guide/graph/kotlin): build libraries that don't depend on Android, and
  add Maven libraries.
- [Run Tests](/guide/graph/testing): find out why a test failed, or run a single
  one.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
