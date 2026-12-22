# Kotlin JVM Builds and Tests

Build, run, and test Kotlin and Java code on the JVM with Struo, and skip what
hasn't changed. You describe the code in a `struo.toml`.

For Android code, use the [Android guide](/guide/graph/android). Struo can't read a
Gradle build that uses the Kotlin plugin. See
[Use Struo next to Gradle](#use-struo-next-to-gradle) if you have one.

## Prerequisites

You need the Kotlin compiler and a Java Development Kit (JDK), on Linux or macOS.
You don't need Gradle or Docker. Check both:

```sh
kotlinc -version
javac -version
```

Set `JAVA_HOME` to your JDK. If you install Java with
[mise](https://mise.jdx.dev/) and use its shims, you can skip this. Without either,
the build fails with `java: command not found`.

## Declare targets

### Declare a library and binary

Copy the starter into an empty directory and list its
[targets](/guide/concepts#target):

```sh
struo edit materialize-example kotlin_jvm_binary kotlin-jvm-binary-minimal
struo query targets
```

```text
targets:
  Greeting (kotlin_jvm_library) [build, metadata]
    tool kotlin: kotlinc
    tool java: javac
  Hello (kotlin_jvm_binary) [build, run, metadata]
    tool kotlin: kotlinc
    tool java: java
    tool java: javac
```

The words in brackets are the commands each target accepts. The targets come from
`struo.toml`:

```toml
[[target]]
name = "Greeting"
kind = "kotlin_jvm_library"
srcs = ["src/main/kotlin/dev/struo/greeting/**/*.kt"]

[target.attrs]
module_name = "greeting"

[[target]]
name = "Hello"
kind = "kotlin_jvm_binary"
srcs = ["src/main/kotlin/dev/struo/hello/**/*.kt"]
deps = ["./Greeting"]

[target.attrs]
main_class = "dev.struo.hello.MainKt"
args = ["Struo"]
```

`./Greeting` means the target `Greeting` in the same `struo.toml`. `args` are the
arguments the program receives.

### Build and run

```sh
struo build Hello
struo run Hello
```

`struo build` compiles the library first, then the program, and writes
`.struo/out/Hello/Hello.jar`. Build again without changing anything and Struo
reports a cache hit. `struo run` starts the program and ends with what it printed:

```text
Hello, Struo!
```

### Run host-side tests

Create `src/test/kotlin/dev/struo/greeting/GreetingTest.kt`:

```kotlin
package dev.struo.greeting

class GreetingTest {
    fun testGreeting() {
        check(greeting("Struo") == "Hello, Struo!")
    }
}
```

Add a target for the tests:

```toml
[[target]]
name = "GreetingTests"
kind = "kotlin_jvm_test"
srcs = ["src/test/kotlin/**/*.kt"]
deps = ["./Greeting"]
```

Run one test target by name, or every test in the workspace:

```sh
struo test GreetingTests
struo test
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 551 ms
  GreetingTests: 1 passed, 0 failed, 0 skipped (1 total)
```

Without a test framework, Struo runs methods whose names start with `test`. To use
JUnit, add its libraries as [prebuilt archives](#import-prebuilt-java-archives) and
set `test_framework`:

```toml
[target.attrs]
test_framework = "junit5"
```

Use `"junit4"` for JUnit 4. Set one of them if your tests use setup and teardown
methods, rules, or parameters, because Struo ignores those otherwise. The
[`kotlin_jvm_test` reference](/reference/prelude/kotlin_jvm_test) lists the
libraries each one needs.

## Manage dependencies

### Import prebuilt Java archives

Use `java_import` for JAR files in your repository:

```toml
[[target]]
name = "TestLibraries"
kind = "java_import"

[target.attrs]
jars = ["third_party/junit-4.13.2.jar", "third_party/hamcrest-core-1.3.jar"]
```

Then add `"./TestLibraries"` to the `deps` of any Kotlin or Android target.

To download Maven libraries listed in a `gradle.lockfile`, use
[`gradle_dependencies`](/reference/prelude/gradle_dependencies).

### Model classpath roles

`deps` makes a library available when compiling and when running. Use
`[target.dependencies]` when you need something more specific:

```toml
[target.dependencies]
associates = ["./FriendModule"]
exported_deps = ["./PublicTypes"]
provided_deps = ["./CompileApi"]
runtime_deps = ["./RuntimeSupport"]
```

- `associates` lets this target use the `internal` declarations of another one.
- `exported_deps` also makes the library available to targets that depend on this
  one, like `api` in Gradle.
- `provided_deps` is for compiling only, like `compileOnly`.
- `runtime_deps` is for running only, like `runtimeOnly`.

## Compile Java sources

List `.java` files in `srcs`, alone or together with Kotlin. Each language can use
the other:

```toml
[[target]]
name = "Greeting"
kind = "kotlin_jvm_library"
srcs = ["src/main/kotlin/**/*.kt", "src/main/java/**/*.java"]

[target.attrs]
jvm_target = "17"
```

`jvm_target` is the oldest Java version that can run the result. The default is
`17`. Pass compiler options with `javac_opts` and `kotlinc_opts`.

## Package resources

`resource_dirs` copies the contents of a directory into a library's JAR:

```toml
[target.attrs]
resource_dirs = ["src/main/resources"]
```

The directory can't contain symbolic links. Set `manifest` to a file to use your
own JAR manifest.

## Use compiler plug-ins

Put the plug-in's JAR in your repository and pass its options:

```toml
[target.attrs]
compiler_plugin_jars = ["tools/serialization-plugin.jar"]
compiler_plugin_options = [
  "plugin:org.example.serialization:enabled=true",
]
```

Struo doesn't run annotation processors or Kotlin Symbol Processing. Generate that
code in a [script](/guide/scripted/) and list the result in `srcs`.

## Compile multiplatform source sets

To build the JVM side of a Kotlin Multiplatform module, keep the JVM sources in
`srcs` and list the shared ones in `source_sets`:

```toml
[[target]]
name = "Result"
kind = "kotlin_jvm_library"
srcs = ["src/jvmMain/kotlin/**/*.kt"]

[target.attrs]
source_sets = { commonMain = ["src/commonMain/kotlin/**/*.kt"], nonJsMain = ["src/nonJsMain/kotlin/**/*.kt"] }
source_set_depends_on = { nonJsMain = ["commonMain"] }
```

`expect` and `actual` declarations match as they do in Gradle.
`source_set_depends_on` is the same as `dependsOn`. Tests list `commonTest` the
same way on a `kotlin_jvm_test`.

To use Kotlin code in an Apple app, build it with
[`kotlin_apple_framework`](/reference/prelude/kotlin_apple_framework).

## Support several Java releases in one JAR

A multi-release JAR holds newer versions of some classes. Put the base classes in
`srcs` and the newer ones in `versioned_java_sources`:

```toml
[target.attrs]
jvm_target = "1.8"
versioned_java_sources = { "14" = ["src/main/java14/**/*.java"], "16" = ["src/main/java16/**/*.java"] }
```

Your JDK must support every release you list.

To add a Java module descriptor, put `module-info.java` in a group for Java 9 or
later and set `java_module_name` to the name it declares. List the modules it
requires, other than the JDK's, as `java_module_deps` under
`[target.dependencies]`. If the program also needs them when it runs, add them to
`runtime_deps`.

## Local incremental compilation

On Linux, with Kotlin 2.4.21 and JDK 17, Struo can recompile only the files an edit
affects instead of the whole target. This is off by default. Turn it on in the
root `struo.toml`:

```toml
[local_execution_state]
enabled = true
max_size = "2GiB"
```

The first build downloads the Kotlin tools it needs. It applies to libraries and
binaries that contain only Kotlin, use no compiler plug-ins or extra compiler
options, and target Java `1.8`, `11`, or `17`. Everything else compiles as before.
Measure an edit in your project to see whether it helps.

These results stay on your computer and aren't shared with your team. See
[local execution state](/reference/manifest#local-execution-state).

## Use Struo next to Gradle

When Struo finds a Gradle build that uses the Kotlin plugin, commands such as
`struo query targets` stop with an error about unsupported plugins. Tell Struo to
ignore the Gradle files in the `struo.toml` at the root of the repository:

```toml
[workspace]
exclude = ["**/build.gradle", "**/build.gradle.kts"]
```

Then describe one module at a time, starting with one that has few dependencies.
Gradle keeps building the rest.

## Target kinds

- [`kotlin_jvm_library`](/reference/prelude/kotlin_jvm_library)
- [`kotlin_jvm_binary`](/reference/prelude/kotlin_jvm_binary)
- [`kotlin_jvm_test`](/reference/prelude/kotlin_jvm_test)
- [`kotlin_apple_framework`](/reference/prelude/kotlin_apple_framework)
- [`java_import`](/reference/prelude/java_import)

## Next steps

- [Run Tests](/guide/graph/testing): find out why a test failed, or run a single
  one.
- [Android](/guide/graph/android): use a Kotlin library in an Android app.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
