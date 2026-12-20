# `mix_source_metadata`

Evaluates a dependency manifest without selecting versions or fetching its dependencies; resolver-owned Git sources are acquired at an exact commit first.

See [`mix_dependencies`](/reference/prelude/mix_dependencies) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `source_root` | string | yes |  |  |
| `mix_env` | string | no | `prod` |  |
| `mix_target` | string | no | `host` |  |
| `env` | map&lt;string, string&gt; | no | `{}` | Keyed dependency system environment used during manifest evaluation. |
| `_mix_env_unset` | list&lt;string&gt; | no | `[]` | Resolver-owned dependency system environment removals. |
| `_mix_context_inputs` | list&lt;string&gt; | no | `[]` | Resolver-owned supporting input globs projected at workspace-relative paths. |
| `_mix_root` | bool | no | `false` | Resolver-owned root manifest evaluation mode. |
| `_mix_manifest` | string | no | `mix.exs` | Resolver-owned root manifest path. |
| `_mix_lockfile` | string | no | `mix.lock` | Resolver-owned native lock path. |
| `_mix_publication` | string | no | `{}` | Resolver-owned original configuration, file and directory preimages. |
| `_mix_git_url` | string | no | `` | Resolver-owned anonymous Git source URL. |
| `_mix_git_revision` | string | no | `` | Resolver-owned immutable Git commit; absence requests retained references. |
| `_mix_git_subdir` | string | no | `` | Resolver-owned project directory inside the acquired repository. |
| `_mix_git_submodules` | bool | no | `false` | Resolver-owned recursive acquisition of exact nested Git pins. |
| `_mix_source_app` | string | no | `` | Resolver-owned native application identity for local or acquired source metadata. |
| `_mix_source_manager` | string | no | `` | Resolver-owned explicit or inherited native build manager. |
| `_mix_git_offline` | bool | no | `false` | Resolver-owned cache-only Git acquisition policy. |
| `_mix_git_refresh` | string | no | `initial` | Resolver-owned retained Git reference observation generation. |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Package-relative globs that test selection and test discovery bindings leave out of `srcs`. Generated local metadata targets list the build, dependency, and `node_modules` trees inside the dependency, which manifest evaluation never reads. |

## Providers and verbs

Providers: `mix_metadata`, `mix_source`.

- `build`: output groups `default`.
