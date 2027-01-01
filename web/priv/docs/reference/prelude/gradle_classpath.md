# `gradle_classpath`

A `gradle_classpath` holds the JARs of one Gradle configuration, such as `compileClasspath`.
[`gradle_dependencies`](/reference/prelude/gradle_dependencies) creates one for each configuration,
named `<owner>.configuration.<configuration>`. You don't declare it yourself. Kotlin, Java, and
Android targets depend on the configuration they need, so they don't wait for the JARs of others.

## Example

```starlark
kotlin_jvm_library(
    name = "app",
    srcs = ["src/main/kotlin/**/*.kt"],
    dependencies = {
        "provided_deps": ["./deps.configuration.compileClasspath"],
        "runtime_deps": ["./deps.configuration.runtimeClasspath"],
    },
)
```

To see a project that leads to one, print its starter:

```sh
struo query example gradle_classpath gradle-dependencies-minimal
```

## Attributes

Struo sets every attribute.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `configuration` | string | yes |  | Name of the Gradle configuration |
| `_selected_coordinates` | list&lt;string&gt; | no | `[]` | The chosen modules, for a lockfile update |
| `_affected_srcs` | list&lt;string&gt; | no | `[]` | Files that select dependent tests when they change |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `maven_artifact` | The [JARs and AARs](/reference/prelude/maven_artifact) of the configuration |

## Providers and verbs

The target emits `java_library` with `transitive_compile_jars` and `transitive_runtime_jars`. Its
verb is `build`, with the `default` and `jar` output groups.

A module without a JAR adds nothing, and a path appears once. Paths imported from a lockfile are
sorted by coordinates, because the lockfile doesn't say how modules depend on each other. With
`requirements`, they follow the order of the dependencies.

An AAR adds its classes and JARs, and its assets and native libraries in `transitive_asset_roots`,
`transitive_asset_files`, and `transitive_android_native_libraries`. An AAR with resources, a
manifest to merge, or consumer rules fails.
