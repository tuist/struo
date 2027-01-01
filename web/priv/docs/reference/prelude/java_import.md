# `java_import`

A `java_import` makes existing JARs available to Kotlin and Android targets. Declare one for JARs
that are in your repository. To download the ones that a Gradle lockfile selects, use
[`gradle_dependencies`](/reference/prelude/gradle_dependencies).

## Example

```starlark
java_import(
    name = "JUnit",
    jars = ["third_party/junit-4.13.2.jar", "third_party/hamcrest-core-1.3.jar"],
)

kotlin_jvm_test(
    name = "GreetingTests",
    srcs = ["src/test/kotlin/**/*.kt"],
    deps = ["./Greeting", "./JUnit"],
    test_framework = "junit4",
)
```

Print the complete starter, with its source files:

```sh
struo query example java_import java-import-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `jars` | list&lt;string&gt; | yes |  | Package-relative archive paths or patterns, or absolute host paths |

A path or pattern that matches nothing fails with the
`java_import_jar_not_found` diagnostic.

Struo reads paths in the package from the workspace. It copies absolute paths into the build
directory, so results depend on what a JAR contains and not on where it is.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `kotlin_jvm_library`, `java_library` | Libraries the archives need, propagated to consumers' compile and runtime classpaths |
| `runtime_deps` | `kotlin_jvm_library`, `java_library` | Libraries propagated only to consumers' runtime classpaths |

## Providers

The target emits `java_library` with `jars`, `transitive_compile_jars`,
`transitive_runtime_jars`, and `transitive_data`. JARs are on the compile and runtime
classpaths of the targets that use them. Android assets and native libraries of both kinds of
dependencies are passed on too.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `jar` |
