# `mix_resolved_dependencies`

A `mix_resolved_dependencies` joins the packages that
[`mix_dependencies`](/reference/prelude/mix_dependencies) selected and writes a proposed
`mix.lock`. `mix_dependencies` creates it once selection is done. You don't declare it yourself.

Print a starter that declares one of each kind in this group:

```sh
struo query example mix_resolved_dependencies mix-acquisition-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `lock_text` | string | yes |  | Proposed text of `mix.lock` |
| `previous_text` | string | yes |  | Text of the current `mix.lock` |
| `lock_exists` | bool | yes |  | Whether `mix.lock` exists now |
| `destination` | string | yes |  | Workspace-relative path of the lockfile to update |
| `path_destinations` | map&lt;string, string&gt; | no | `{}` | Workspace-relative directories of path dependencies |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | The compiled packages |

## Providers and verbs

The target emits `elixir_app` and `mix_dependency_set`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## Details

The outputs are `mix.lock` and `source-update.json`. The second records the SHA-256 of the
current lockfile, or that there is none, plus the other files that must be unchanged. Building
the target does not change your lockfile; see
[Update mix.lock](/reference/prelude/mix_dependencies#update-mixlock). A target declared by
hand checks only the previous lockfile.
