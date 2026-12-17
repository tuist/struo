# `alias`

Give a target a second name.

## Description

Stands for the target in `actual`. `struo build`, `struo run`, and
`struo test` on the alias act on `actual`, and a target that names the alias
in `deps`, `srcs`, or another dependency role depends on `actual` instead.
An alias can point at another alias; a cycle fails graph loading.

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `actual` | string | yes | The target this name stands for, such as `./app` or `tools/gen` |

`actual` is not configurable.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `actual` | any target | The target named in `actual`, at most one |

## Providers and capabilities

Analysis of the alias itself returns the providers of `actual`. It exposes
`build` with the `default` output group; commands run on the alias reach the
capabilities of `actual`.

## Example

```python
alias(name = "version", actual = "./version_file")
```
