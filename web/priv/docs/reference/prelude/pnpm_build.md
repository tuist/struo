# `pnpm_build`

A `pnpm_build` runs the `build` script of one package in a pnpm workspace and caches the files
it makes. [`pnpm_workspace`](/reference/prelude/pnpm_workspace) creates one for each package
with such a script. You don't declare it yourself.

Print a starter that creates some:

```sh
struo query example pnpm_build pnpm-workspace
```

## Attributes

The attributes are those of
[`javascript_build`](/reference/prelude/javascript_build#attributes). Struo fills them in from
the package's script and from the `pnpm_workspace` target, so change them there.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_dependency_set`, `javascript_build`, `struo_test_info` | The workspace's installed dependencies, and the scripts that must run first |

## Providers and verbs

The target emits `javascript_build`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `products` |

## Outputs

The `build_outputs` map of the `pnpm_workspace` target says which files the script makes. Struo
puts them in the target's output directory, not in your checkout, and gives them to the scripts
that depend on this one.
