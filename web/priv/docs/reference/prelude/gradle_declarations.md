# `gradle_declarations`

Struo-owned strict Gradle declaration reader. Loading does not invoke Gradle or Java. Unsupported syntax and plugin semantics produce `gradle_dsl_unsupported` rather than native extraction or an approximate graph.

See [`gradle_workspace`](/reference/prelude/gradle_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `java_home` | string | no |  | Retained for compatibility; loading does not invoke Java. |
| `gradle_home` | string | no |  | Retained for compatibility; loading does not invoke Gradle. |
| `project_dir` | string | no |  | Retained for compatibility; Java relative repository URLs resolve against the declaring package. |
| `declaration_files` | map&lt;string,string&gt; | no |  | Captured declaration bytes. Without this attribute, Struo reads declared `srcs`. |
| `configurations` | list&lt;string&gt; | yes |  |  |
| `project_compilation` | bool | no | `False` | Include the supported JVM compilation model. |

## Providers and capabilities

Providers: `gradle_declarations`.

- `build`: output groups `default`.
