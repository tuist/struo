# `filegroup`

Name a group of files.

## Description

Groups the files that `srcs` matches with the files of the targets `srcs`
names, such as a `genrule`. Targets that accept targets in `srcs` receive the
whole group when they name the filegroup there, so several targets can list a
set of files once.

A filegroup runs no command. Building it builds the targets it names.

## Attributes

A filegroup has no attributes beyond `srcs` and `visibility`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `srcs` | `files` | Targets named in `srcs` whose files join the group |

## Providers and capabilities

The target emits `files`, the group's paths, and exposes `build` with the
`default` output group.

## Example

```python
genrule(name = "stamp", outs = ["stamp.txt"], cmd = "echo generated > $@")

filegroup(
    name = "data",
    srcs = glob(["data/*.txt"]) + ["./stamp"],
)
```
