# `lock_proposal`

A `lock_proposal` holds the version pins that a project's resolver proposes for its directory
under `struo.lock`. `struo lock` creates and builds it, then writes the files. Nobody declares
one by hand.

See [pin crate versions](/guide/graph/rust#pin-crate-versions) for the command. To write a
resolver that returns one, see the `lock` option of `target_kind` in
[module authoring](/reference/modules/).

Print a project that `struo lock` works on:

```sh
struo query example lock_proposal cargo-struo-lock
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `files` | map&lt;string, string&gt; | yes |  | File contents by file name, one file per package. Empty when the project needs no pins |
| `notes` | list&lt;string&gt; | no | `[]` | What `struo lock` tells the user about these pins, such as the lockfile they were imported from |

## Providers and verbs

The target emits `lock_proposal`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
