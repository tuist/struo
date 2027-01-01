# `kotlin_jvm_binary`

A `kotlin_jvm_binary` compiles Kotlin, Java, or mixed sources into a JAR and runs its main
class. Declare one for each program you start with `struo run`.

## Example

```starlark
kotlin_jvm_binary(
    name = "Hello",
    srcs = ["src/main/kotlin/**/*.kt"],
    deps = ["./Greeting"],
    dependencies = {"runtime_deps": ["./RuntimeSupport"]},
    main_class = "dev.struo.hello.MainKt",
    args = ["Struo"],
)
```

`struo run Hello` builds the JAR and its dependencies, then starts `dev.struo.hello.MainKt`.

Print the complete starter, with its source files:

```sh
struo query example kotlin_jvm_binary kotlin-jvm-binary-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `main_class` | string | yes |  | Fully qualified Kotlin main class, such as `dev.struo.hello.MainKt` |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed to the main class |
| `jvm_flags` | list&lt;string&gt; | no | `[]` | Flags passed to the Java virtual machine before the classpath |
| `run_env` | map&lt;string,string&gt; | no | `{}` | Environment variables passed to the Java runtime |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited before `run_env` overrides |
| `java` | string | no | host tool | Override the Java runtime path |

The [attributes of `kotlin_jvm_library`](/reference/prelude/kotlin_jvm_library#attributes) also
apply, except `manifest`, `jar`, `resource_dirs`, `versioned_java_sources`, and
`java_module_name`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `kotlin_jvm_library`, `java_library` | Libraries used for compilation and runtime |
| `associates` | `kotlin_jvm_library` | Friend modules whose internal declarations are visible during compilation |
| `exported_deps` | `kotlin_jvm_library`, `java_library` | Libraries exported to downstream compile and runtime classpaths |
| `provided_deps` | `kotlin_jvm_library`, `java_library` | Libraries available for compilation but omitted from runtime |
| `runtime_deps` | `kotlin_jvm_library`, `java_library` | Libraries added only to runtime |

## Providers and verbs

The target emits `kotlin_jvm_binary`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `default`, `jar` |  |
| `run` | `default` | `jar` |
| `metadata` | none |  |

`struo query affected-tests` uses `metadata` to find the files the target reads besides `srcs`.

`run` uses the Java runtime on your computer. `build` produces a JAR without its dependencies, a
launcher, or an installer. To distribute the program, package the JAR and its runtime
dependencies in a separate step.

## Outputs

| Output | Location |
| --- | --- |
| Java archive | `.struo/out/<target>/<output>` |
| Run log | `.struo/out/<target>/run/stdout.log` |
| Run result | `.struo/out/<target>/run/run.json` |
