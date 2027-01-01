# `gradle_declarations`

A `gradle_declarations` target shows what Struo reads from a Gradle script: its repositories,
dependencies, and Java settings. Declare one to inspect that. To compile the project, use
[`gradle_workspace`](/reference/prelude/gradle_workspace), which reads scripts the same way and
without running Gradle or Java.

## Example

```starlark
gradle_declarations(
    name = "declarations",
    srcs = ["build.gradle", "settings.gradle"],
    configurations = ["compileClasspath"],
)
```

Print the complete starter, with its source files:

```sh
struo query example gradle_declarations gradle-declarations-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `java_home` | string | no |  | Accepted without effect |
| `gradle_home` | string | no |  | Accepted without effect |
| `project_dir` | string | no |  | Accepted without effect. Relative repository URLs start from the package |
| `declaration_files` | map&lt;string,string&gt; | no |  | Set by Struo: the text of the scripts. Without it, Struo reads `srcs` |
| `configurations` | list&lt;string&gt; | yes |  | Gradle configurations to read, such as `compileClasspath` |
| `project_compilation` | bool | no | `False` | Read the Java compiler settings too |

A declaration Struo can't read fails with
[`gradle_dsl_unsupported`](/reference/prelude/gradle_workspace#fix-a-gradle_dsl_unsupported-error).

## Providers and verbs

The target emits `gradle_declarations`. Its verb is `build`, with the `default` output group.
