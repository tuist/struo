# `pnpm_test`

A `pnpm_test` runs the `test` script of one package in a pnpm workspace and caches the result.
[`pnpm_workspace`](/reference/prelude/pnpm_workspace) creates one for each package with such a
script. You don't declare it yourself.

Print a starter that creates one:

```sh
struo query example pnpm_test pnpm-workspace
```

## Attributes

The attributes are those of
[`javascript_build`](/reference/prelude/javascript_build#attributes). Struo fills them in from
the package's script and from the `pnpm_workspace` target, so change them there.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_dependency_set`, `javascript_build`, `struo_test_info` | The workspace's installed dependencies, and the builds named in `test_builds` |

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `test` | `default`, `test_results`, `logs` |

## Results

The whole script is one test. Struo keeps its result and log, and cannot list or filter the
cases in it. Tests do not run builds by themselves: when a test needs built files, name the
build in `test_builds` of the `pnpm_workspace` target.
