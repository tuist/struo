# `gradle_declarations`

Resolver-owned, confined Gradle 8.14.3 declaration producer. It never selects the production dependency graph.

See [`gradle_workspace`](/reference/prelude/gradle_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `java_home` | string | no |  | Java home; direct producers default to JAVA_HOME or the resolved java executable. |
| `gradle_home` | string | no |  | Gradle home; direct producers default to GRADLE_HOME or the resolved gradle executable. |
| `project_dir` | string | no |  | Original project location for local repository URLs; defaults to the owning package. |
| `declaration_files` | map&lt;string,string&gt; | no |  | Resolver-owned captured source bytes; direct producers capture their declared srcs during analysis. |
| `configurations` | list&lt;string&gt; | yes |  |  |
| `project_compilation` | bool | no | `False` | Resolver-owned request to export the supported main Java compiler model. |

## Providers and capabilities

Providers: `gradle_declarations`.

- `build`: output groups `default`.
