# `kotlin_jvm_library`

Kotlin library for the Java virtual machine.

## Description

Compiles Kotlin sources with `kotlinc` into one Java archive. The provider can
feed other Kotlin targets and Android targets that accept `java_library`.

If `srcs` contains only `.java` files, Struo compiles them directly with
`javac`. In a mixed target, `kotlinc` reads the Java sources so Kotlin can
reference Java declarations, then `javac` compiles them against the Kotlin
classes, so Java can reference Kotlin declarations too. Both class trees are
merged into the archive with fixed entry timestamps and permissions, so the
archive bytes depend only on the class files. `javac` receives
`--release` derived from `jvm_target` (`1.8` becomes `8`) unless `javac_opts`
sets `--release`, `-source`, or `-target`.
Dependency roles distinguish normal, friend, exported, compile-only, and
runtime-only classpaths.

Kotlin Multiplatform modules declare their shared source sets in
`source_sets`, such as `commonMain`, and keep the JVM source set in `srcs`.
Each source set compiles as its own fragment, so an `expect` declaration in
`commonMain` matches its `actual` in the JVM sources, as it does when the
Kotlin Gradle plugin compiles a JVM target. Sources in `srcs` outside every
source set form the JVM fragment, which refines every declared source set.
Intermediate source sets name their parents in `source_set_depends_on`.
Each Kotlin file belongs to one source set.

By default, an edit recompiles the whole target. On Linux with Kotlin 2.4.21 and
JDK 17, Kotlin-only targets can opt in to
[local incremental compilation](/guide/graph/kotlin#local-incremental-compilation).

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `module_name` | string | no | target name | Kotlin module name |
| `output` | string | no | `<target>.jar` | Output Java archive file name |
| `manifest` | string | no | none | Package-relative JAR manifest input |
| `jar` | string | no | resolved JDK tool | Override the JDK archive tool used with a manifest, resources, or versioned classes |
| `resource_dirs` | list&lt;string&gt; | no | `[]` | Package-relative directories copied into the JAR root |
| `versioned_java_sources` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Java releases (9 and newer) mapped to source patterns for a multi-release JAR |
| `java_module_name` | string | no | none | Name in a versioned `module-info.java`. Patches base classes into that module and puts `java_module_deps` and Kotlin stdlib on the module path. |
| `jvm_target` | string | no | `17` | Java virtual machine bytecode target |
| `language_version` | string | no | compiler default | Kotlin language version |
| `api_version` | string | no | compiler default | Kotlin application programming interface version |
| `kotlinc_opts` | list&lt;string&gt; | no | `[]` | Additional Kotlin compiler arguments |
| `source_sets` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Kotlin Multiplatform source set name to source patterns, each compiled as its own fragment |
| `source_set_depends_on` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Source set name to the source sets it depends on |
| `compiler_plugin_jars` | list&lt;string&gt; | no | `[]` | Package-relative Kotlin compiler plug-in Java archives |
| `compiler_plugin_options` | list&lt;string&gt; | no | `[]` | Kotlin compiler plug-in options passed through `-P` |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data patterns propagated to binaries |
| `kotlinc` | string | no | host tool | Override the Kotlin compiler path |
| `kotlin_home` | string | no | inferred | Kotlin installation root used to find the standard library |
| `kotlin_stdlib` | string | no | inferred | Override the Kotlin standard library Java archive path |
| `java_home` | string | no | `JAVA_HOME` | Java runtime home exposed to the compiler |
| `javac` | string | no | host tool | Override the Java compiler used for Java sources |
| `javac_opts` | list&lt;string&gt; | no | `[]` | Additional Java compiler arguments for Java sources |

There are no attributes for Java annotation processing or Kotlin symbol
processing. Keep these steps behind a [`script`](/reference/prelude/script)
target.

### Package resources

Struo copies the contents of each directory in `resource_dirs` to the root of the
JAR. The directories and their files must not be symlinks. Select a custom
`META-INF/MANIFEST.MF` with `manifest`, and declare `META-INF/versions` classes
with `versioned_java_sources`; a resource directory that contains either one
fails.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `kotlin_jvm_library`, `java_library` | Libraries used for compilation and runtime |
| `associates` | `kotlin_jvm_library` | Friend modules whose internal declarations are visible during compilation |
| `exported_deps` | `kotlin_jvm_library`, `java_library` | Libraries exported to downstream compile and runtime classpaths |
| `provided_deps` | `kotlin_jvm_library`, `java_library` | Libraries available for compilation but omitted from this target's runtime classpath |
| `runtime_deps` | `kotlin_jvm_library`, `java_library` | Libraries added only to this target's runtime classpath |
| `java_module_deps` | `kotlin_jvm_library`, `java_library` | Compile-only libraries whose own JARs go on the module path when compiling a versioned descriptor |

Declare named roles in `dependencies`. To depend on a prebuilt Java
archive, declare it with [`java_import`](/reference/prelude/java_import).

## Providers

The target emits `kotlin_jvm_library` and `java_library`.

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `compile_jar` | string | Java archive used on compile classpaths |
| `runtime_jar` | string | Java archive used on runtime classpaths |
| `transitive_compile_jars` | list&lt;string&gt; | Compile classpath propagated to consumers |
| `transitive_runtime_jars` | list&lt;string&gt; | Runtime classpath propagated to consumers |
| `transitive_data` | list&lt;string&gt; | Runtime data propagated to binaries |
| `transitive_asset_roots` | list&lt;string&gt; | Android asset directories from runtime-bearing dependency roles |
| `transitive_asset_files` | list&lt;string&gt; | Android asset files from runtime-bearing dependency roles |
| `transitive_android_native_libraries` | list&lt;record&gt; | Android ABI/path records from runtime-bearing dependency roles |

Android payloads follow the runtime closure, including ordinary, associated,
exported and runtime dependencies, but excluding compile-only roles.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `jar` |

## Outputs

| Output | Location |
| --- | --- |
| Java archive | `.struo/out/<target>/<output>` |
| Kotlin classes, with Java sources | `.struo/out/<target>/kotlin_classes` |
| Java classes, with Java sources | `.struo/out/<target>/java_classes` |

With `manifest`, `resource_dirs`, or `versioned_java_sources`, a separate step
packages the compiled classes with `jar` from JDK 17 or newer. Archive entry
timestamps are fixed, and the packaged files and the archive tool participate in
caching. Without any of these attributes or Java sources, the Kotlin compiler
writes the archive directly. Struo does not infer publication metadata or
invent library versions.

## Example

```starlark
kotlin_jvm_library(
    name = "Greeting",
    srcs = ["src/main/kotlin/**/*.kt"],
    dependencies = {
        "provided_deps": ["./CompileApi"],
        "runtime_deps": ["./RuntimeSupport"],
    },
    module_name = "greeting",
    jvm_target = "17",
)
```
