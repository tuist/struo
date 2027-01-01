# `android_instrumentation_test`

An `android_instrumentation_test` installs an app and its test package on a connected device
or emulator and runs the tests there. Declare one for tests that need a real Android system.
For tests that can run on your computer, use
[`android_local_test`](/reference/prelude/android_local_test).

## Example

```starlark
android_binary(
    name = "GreetingApp",
    srcs = ["src/main/**/*.kt"],
    application_id = "dev.struo.greeting",
    namespace = "dev.struo.greeting",
    manifest = "AndroidManifest.xml",
    resource_files = [],
)

android_binary(
    name = "GreetingInstrumentationApk",
    srcs = ["src/androidTest/**/*.kt"],
    application_id = "dev.struo.greeting.test",
    namespace = "dev.struo.greeting.test",
    manifest = "AndroidTestManifest.xml",
    resource_files = [],
    instruments = "./GreetingApp",
)

android_instrumentation_test(
    name = "GreetingInstrumentationTests",
    deps = ["./GreetingApp", "./GreetingInstrumentationApk"],
    test_app = "./GreetingInstrumentationApk",
    instrumentation_runner = "dev.struo.greeting.StruoInstrumentationRunner",
    labels = ["device"],
)
```

The tests are an `android_binary` too. Its `instruments` attribute names the app under test.
The starter brings its own small instrumentation runner, so it doesn't need AndroidX. Both
packages are signed with your Android debug key, which has to exist at
`~/.android/debug.keystore`.

Print the complete starter, with its source files:

```sh
struo query example android_instrumentation_test android-instrumentation-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `test_app` | target | no | inferred | Optional test package target used when more than one dep sets `instruments` |
| `android_sdk` | string | no | env | Android SDK root, otherwise `ANDROID_HOME` or `ANDROID_SDK_ROOT` |
| `adb` | string | no | SDK platform-tools | Path of the Android Debug Bridge, `adb` |
| `adb_serial` | string | no |  | Serial number of the device to use, as listed by `adb devices` |
| `javac` | string | no | host tool | Override `javac` path used to compile the host result parser |
| `java` | string | no | host tool | Override `java` runtime path used by the host result parser |
| `java_home` | string | no | env | Override `JAVA_HOME` passed to host Java tools |
| `instrumentation_runner` | string | no | `androidx.test.runner.AndroidJUnitRunner` | Instrumentation runner class or component passed to `am instrument` |
| `instrumentation_args` | map&lt;string,string&gt; | no | `{}` | Extra `am instrument -e` arguments |
| `test_class` | string | no |  | Class or `class#method` to run, passed as `-e class` |
| `clear_package_data` | bool | no | `false` | Clear target and test package data before running instrumentation |
| `disable_animations` | bool | no | `false` | Set Android global animation scales to zero before running instrumentation |
| `env` | map&lt;string,string&gt; | no | `{}` | Bazel-compatible environment variables passed to the host instrumentation runner before `test_env` overrides |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited by the host instrumentation runner before explicit test environment values |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Environment variables passed to the host instrumentation runner |
| `args` | list&lt;string&gt; | no | `[]` | Raw arguments appended to the Android instrumentation command before its component |
| `support_apks` | list&lt;string&gt; | no | `[]` | Package-relative application package globs installed before the instrumentation application |
| `target_device` | string | no | empty | Unsupported. Use `adb_serial` |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through `struo_test_info` for test discovery |
| `timeout_ms` | int | no |  | Optional test timeout in milliseconds |

Struo doesn't start a device for the tests, so a non-empty `target_device` fails
validation. Connect the device first and select it with `adb_serial`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `android_apk` | The app under test and an `android_binary` test package whose `instruments` attribute points at that app |

## Providers

The target emits `android_instrumentation_test` and `struo_test_info`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `test` | `default`, `test_results`, `logs` |

## Outputs

| Output | Location |
| --- | --- |
| Test results | `.struo/out/<target>/test/test_results.json` |
| Test log | `.struo/out/<target>/test/android-instrumentation-test.log` |
| Native runner output | `.struo/out/<target>/test/native_results.txt` |

## Behavior

Struo never reuses a result of this target, because it depends on the state of the
device. It waits for a device, installs the app under test, installs the test
package, optionally clears package data, and optionally disables animations.
Files matched by `support_apks` are installed after the app under test and
before the test package. Struo then runs:

```sh
adb shell am instrument -w -r <args> <test-package>/<runner>
```

`instrumentation_args` entries become repeated `-e key value` arguments.
`test_class` becomes `-e class <value>`.

After a complete run, `struo query test-manifest` lists the tests, and you can run one of them. Struo
passes it as the same `class` argument, which the instrumentation runner has to support.

The run succeeds only when the device reports that the instrumentation ended successfully.
When the app crashes, the test fails even if `adb` itself exits without an error.
