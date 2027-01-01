# `alias`

An `alias` gives a target a second name. Declare one when you move or rename a target and
other targets, or people, still use the old name.

## Example

```starlark
genrule(
    name = "version_file",
    srcs = ["VERSION"],
    outs = ["version.txt"],
    cmd = "cp $< $@",
)

alias(name = "version", actual = "./version_file")
```

`struo build version` builds `version_file`.

Print the complete starter, with its source files:

```sh
struo query example alias alias-minimal
```

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `actual` | string | yes | The target this name stands for, such as `./app` or `tools/gen` |

`actual` doesn't accept `select()`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `actual` | any target | The target named in `actual`, at most one |

## Providers and verbs

`struo build`, `struo run`, and
`struo test` on the alias act on `actual`, and a target that names the alias
in `deps`, `srcs`, or another dependency role depends on `actual` instead.
An alias can point at another alias; a cycle fails graph loading.

The alias emits the providers of `actual`. On its own it has one verb, `build`, with
the `default` output group.
