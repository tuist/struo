# `filegroup`

A `filegroup` gives a set of files one name. Declare one when several targets need the same files,
so that each can list the group instead.

## Example

```starlark
genrule(name = "stamp", outs = ["stamp.txt"], cmd = "echo generated > $@")

filegroup(
    name = "data",
    srcs = glob(["data/*.txt"]) + ["./stamp"],
)
```

The group holds the files that match and the files that `stamp` generates.

Print the complete starter, with its source files:

```sh
struo query example filegroup filegroup-minimal
```

## Attributes

A filegroup has no attributes beyond `srcs` and `visibility`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `srcs` | `files` | Targets named in `srcs` whose files join the group |

## Providers and verbs

The target emits `files`, the group's paths, and exposes `build` with the
`default` output group.

Targets that accept targets in `srcs` receive every file of the group when they name it there. A
filegroup runs no command. Building it builds the targets it names.
