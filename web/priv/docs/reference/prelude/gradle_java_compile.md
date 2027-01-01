# `gradle_java_compile`

A `gradle_java_compile` compiles Java sources with `javac` into an archive that holds only classes.
[`gradle_workspace`](/reference/prelude/gradle_workspace) creates one, named `compileJava`, for a
Gradle project. Declare it yourself when your project uses Gradle features that Struo can't read.

## Example

```starlark
gradle_java_compile(name = "compileJava", srcs = ["src/main/java/**/*.java"])
```

Print the complete starter, with its source files:

```sh
struo query example gradle_java_compile gradle-java-compile-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `java_home` | string | no | `JAVA_HOME`, or the JDK of `javac` on your `PATH` | JDK to compile with |
| `compiler_args` | list&lt;string&gt; | no |  | Options for `javac` |

For a Gradle project, `gradle_workspace` sets `compiler_args` from the script: Java 17 or the version
the script names, UTF-8, debug information, and no annotation processing.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `gradle_classpath` | The [compile classpath](/reference/prelude/gradle_classpath) |

## Providers and verbs

The target emits `gradle_compilation` with `classes_jar`, `transitive_compile_jars`, and
`affected_inputs`. Its verb is `build`, with the `default` output group. It doesn't emit a Java
library, because it knows nothing about the runtime classpath. Resources, JAR settings, and tests
stay with Gradle.

Struo compiles again when a source, a classpath file, or the compiler changes.
