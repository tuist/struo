# `lock_proposal`

The pins a project's resolver proposes for its directory under `struo.lock`.
`struo lock` builds it and writes the files.

See [pin crate versions](/guide/graph/rust#pin-crate-versions) for the command,
and [module authoring](/reference/modules/) for the `lock` option of
`target_kind`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `files` | map<string, string> | yes |  | File contents by file name, one file per package. Empty when the project needs no pins |
| `notes` | list<string> | no | `[]` | What `struo lock` tells the user about these pins, such as the lockfile they were imported from |

## Providers and verbs

Providers: `lock_proposal`.

- `build`: no named output groups.
