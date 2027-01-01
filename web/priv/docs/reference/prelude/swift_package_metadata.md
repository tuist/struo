# `swift_package_metadata`

A `swift_package_metadata` does one step of resolving Swift packages, such as listing the tags
of a repository or evaluating a manifest.
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) and
[`xcode_workspace`](/reference/prelude/xcode_workspace) create them while they load. You don't
declare it yourself, and it never changes your files.

Print a starter that shows one:

```sh
struo query example swift_package_metadata swift-package-metadata-selection
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `operation` | string | yes |  | The step to run, from the table below |
| `location` | string | no | empty | Address of the repository or registry |
| `revision` | string | no | empty | Commit to fetch |
| `checksum` | string | no | empty | Expected SHA-256 of a registry archive |
| `trust_identity` | string | no | empty | Name of the trust policy the saved result belongs to |
| `refresh_identity` | string | no | empty | A new value looks the answer up again |
| `cache_only` | bool | no | `false` | Use only saved results |
| `source` | string | no | empty | Path of the package or archive to read |
| `source_inputs` | list&lt;string&gt; | no | `[]` | Files to copy for `source_snapshot` |
| `discovery` | bool | no | `false` | Accept a manifest that cannot be read, when nothing refers to it |
| `speculative` | bool | no | `false` | Stop after one minute. Struo runs the step again if it needs the result |
| `swift` | string | no | `swift` | Swift command |
| `toolchain_identity` | string | no | empty | Identity of the Swift toolchain, for the cache key |
| `environment` | map&lt;string,string&gt; | no | `{}` | Environment variables for the manifest |
| `selection` | string | no | `{}` | The chosen versions, as JSON |

Struo sets the attributes whose names start with `_`. Don't write them.

| `operation` | What it does |
| --- | --- |
| `git_refs` | Lists the branches and tags of a Git repository |
| `source` | Fetches one commit |
| `registry_metadata` | Fetches a registry's description of a package |
| `registry_archive` | Downloads a package from a registry and checks it |
| `registry_extract` | Unpacks that archive |
| `source_snapshot` | Copies the declared source files |
| `tools` | Reads the Swift tools version of a manifest |
| `manifest` | Evaluates a manifest |
| `selection` | Writes the chosen versions and a proposed lockfile |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `swift_package_metadata` | Steps whose results this one reads |

## Providers and verbs

The target emits `swift_package_metadata`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
