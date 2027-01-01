# `javascript_lockfile`

A `javascript_lockfile` holds a lockfile that Struo proposes.
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) creates these targets when you
set `resolution = "update"`: one for each package of the workspace, and `js.lockfile` for all of them.
You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_lockfile javascript-resolution-pnpm
```

## Attributes

Struo sets every attribute.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `content` | string | yes |  | Text of the lockfile |
| `filename` | string | no | `pnpm-lock.yaml` | File name of the lockfile |
| `source` | string | no | empty | Path of your lockfile, relative to the package. Without it, the target proposes no change to your sources |
| `source_digest` | string | no | empty | SHA-256 checksum of your current lockfile, as 64 hexadecimal digits. Empty when there is none |
| `source_guards` | string | no | `{}` | What the manifests and directories have to contain for the change to apply, as JSON |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_resolution` | The registry answers, or the lockfiles of single packages, that this one was made from |

## Providers, verbs, and outputs

The target emits `javascript_resolution`. Its verb is `build`, with the `default` output group. With
`source`, it also writes `source-proposal.json`. Building never changes your lockfile. Apply the
proposal with [`struo edit sources`](/reference/cli/edit/sources). It applies only while your lockfile
is the one it was made from.

Each package waits only for its own lockfile, so it can build before the rest of the workspace is
resolved. Entries of `js.lockfile` that contradict each other fail. When nothing changes, it keeps the
original text.
