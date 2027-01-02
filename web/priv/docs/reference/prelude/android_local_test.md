# `android_local_test`

An `android_local_test` compiles Java and Kotlin tests for Android code and runs them on your
computer's Java virtual machine, without a device. Declare one for unit tests. Tests that
need Android itself run with Robolectric, as [described below](#test-frameworks), or on a
device with [`android_instrumentation_test`](/reference/prelude/android_instrumentation_test).

## Example

```starlark
android_library(
    name = "Greeting",
    srcs = ["src/main/**/*.kt"],
    namespace = "dev.struo.greeting",
    manifest = "AndroidManifest.xml",
    resource_files = [],
)

android_local_test(
    name = "GreetingTests",
    srcs = ["src/test/**/*.kt"],
    deps = ["./Greeting"],
    labels = ["unit"],
)
```

Print the complete starter, with its source files:

```sh
struo query example android_local_test android-local-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `test_framework` | string | no | `reflection` | `reflection`, `junit4`, or `junit5`. See [test frameworks](#test-frameworks) |
| `coverage_per_test` | bool | no | `false` | Measure which code each test runs. See [coverage](#coverage-assisted-selection) |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Java and Kotlin source files to measure |
| `jacoco_agent` | string | no | empty | Package-relative JaCoCo runtime agent JAR |
| `jacoco_cli` | string | no | empty | Package-relative matching JaCoCo command-line JAR |
| `compile_sdk` | int | no | highest installed | Android SDK platform level used for `android.jar` |
| `build_tools_version` | string | no | highest installed | Android SDK build-tools version |
| `android_sdk` | string | no | env | Android SDK root, otherwise `ANDROID_HOME` or `ANDROID_SDK_ROOT` |
| `java_language_level` | string | no | `17` | Java source and target level passed to `javac` |
| `javac_opts` | list&lt;string&gt; | no | `[]` | Additional `javac` flags |
| `javacopts` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for additional `javac` flags |
| `kotlinc_opts` | list&lt;string&gt; | no | `[]` | Additional `kotlinc` flags |
| `source_sets` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Kotlin Multiplatform test source set name, such as `commonTest`, to Kotlin source patterns, each compiled as its own fragment |
| `source_set_depends_on` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Source set name to the source sets it depends on |
| `classpath` | list&lt;string&gt; | no | `[]` | Additional Java archive files used while compiling and running tests |
| `runtime_classpath` | list&lt;string&gt; | no | `[]` | Additional Java archive files used only while running tests |
| `args` | list&lt;string&gt; | no | `[]` | Additional fully qualified class or `Class#method` filters passed to the local test runner |
| `jvm_flags` | list&lt;string&gt; | no | `[]` | Additional flags passed to the host Java virtual machine before the test classpath. Tests run with `-ea`, as in Gradle; pass `-da` to disable assertions |
| `test_class` | string | no | empty | Optional fully qualified test class or `Class#method` filter |
| `env` | map&lt;string,string&gt; | no | `{}` | Bazel-compatible environment variables passed to the local test runner before `test_env` overrides |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited by the local test runner before explicit test environment values |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Environment variables passed to the local test runner |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through `struo_test_info` for test discovery |
| `timeout_ms` | int | no |  | Optional test timeout in milliseconds |

Declared but unsupported attributes:
`custom_package`, `densities`, `enable_data_binding`, `manifest`,
`manifest_values`, `nocompress_extensions`, `plugins`,
`resource_configuration_filters`, `resource_jars`, `resource_strip_prefix`,
`runtime_deps`, and `stamp`. Setting one stops the build, even to its default.
For libraries that only the running tests need, use the `runtime_deps` role:
`dependencies = {"runtime_deps": ["./TestRuntime"]}`.

To use another copy of a tool than the one Struo finds, set its path in `javac`, `java`,
`java_home`, `kotlinc`, `kotlin_home`, `kotlin_stdlib`, or `aapt2`. All are strings and
optional.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `android_library`, `java_library` | Libraries under test. `android_library` targets also emit the `java_library` provider. |
| `runtime_deps` | `android_library`, `java_library` | Libraries added only to the host test runtime classpath |

## Providers

The target emits `android_local_test` and `struo_test_info`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `classes` |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

## Outputs

| Output | Location |
| --- | --- |
| Test results | `.struo/out/<target>/test/test_results.json` |
| Test log | `.struo/out/<target>/test/android-local-test.log` |
| Native runner output | `.struo/out/<target>/test/native_results.txt` |

## Test frameworks

`reflection`, the default, runs tests without a framework. It calls methods without arguments whose name
starts with `test` or that have the `org.junit.Test` or `kotlin.test.Test` annotation. Add assertion
libraries such as [JUnit](https://junit.org/) through `classpath` and `runtime_classpath`.

It finds top-level classes and static nested ones, and runs inherited public methods once. Anonymous,
local, abstract, and inner classes aren't run. Methods and classes with `org.junit.Ignore` or
`kotlin.test.Ignore` are reported as skipped. It doesn't call setup methods and doesn't support runners
such as Robolectric.

`junit4` runs tests with JUnit 4, including `@Before`, `@After`, rules, expected exceptions, assumptions,
and `@RunWith` runners such as Robolectric. Add JUnit, the runner, and everything they need at run time
through the classpath attributes or `deps`. Struo doesn't read them from Gradle. A test that JUnit can't
start is reported as a failure.

For Robolectric, download its SDK JARs beforehand, list them in `runtime_classpath`, and turn on its
offline mode with `jvm_flags`. Struo doesn't see files that a test downloads. Tests that use Android
resources also need the linked resource package, its `R` classes, and the configuration of the runner. The
resource IDs of a library alone aren't final and don't work.

`junit5` runs tests on the JUnit Platform, like Gradle's `useJUnitPlatform()`. Add the JUnit Platform
launcher, the engines, such as Jupiter, and their dependencies through `classpath` or `deps`. Tests are
named and filtered as in [`kotlin_jvm_test`](/reference/prelude/kotlin_jvm_test#junit5).

## Coverage-assisted Selection

With `coverage_per_test = True`, Struo runs each test on its own and records the code it reaches, as for
[`kotlin_jvm_test`](/reference/prelude/kotlin_jvm_test#coverage-assisted-selection). List the files to
measure in `coverage_sources` and set `jacoco_agent` and `jacoco_cli` to JaCoCo JARs of the same version.
This needs Linux, Python 3, and strace.

Coverage is incomplete for a test that fails, starts another process, or reports more tests than the one
asked for, and when classes aren't measured. Struo keeps selecting such a test by its dependencies. These
measurements aren't cached, and tests on a device aren't measured.

Each file in `coverage_sources` has to be compiled by a target. Classes from `java_import`, `classpath`,
and `runtime_classpath` aren't measured.
