# `javascript_package_build`

A `javascript_package_build` runs the install scripts of a package that you approved, such as one that
compiles native code. [`javascript_dependencies`](/reference/prelude/javascript_dependencies) creates
these targets. You don't declare them yourself. Your targets depend on a
[`node_modules` target](/reference/prelude/javascript_node_modules) instead.

Its attributes all start with an underscore and are set by Struo.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_package_build javascript-dependencies-pnpm
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_package` | The packages it needs |
| `builds` | `javascript_built_packages` | Packages whose own scripts have to run first |

## Providers and verbs

The target emits `javascript_built_packages`, the directories of the finished packages. Its verb is
`build`, with the `default` output group.

## How scripts run

Struo runs `preinstall`, `install`, and `postinstall` in that order, on a copy of the package. A
package waits only for the packages it depends on. Packages that depend on each other share one
target. Their scripts run one after another in a fixed order, and the results are available once all of
them finished. Source files of linked workspace packages count as inputs.

Struo runs the scripts again each time instead of reusing a result, because a script can call any
program on your computer. Packages without approved scripts are cached.

A link that a script creates has to stay inside its package. Install scripts of your own workspace
packages and packages that npm would build with `node-gyp` by itself aren't supported. For the second,
the build fails with `javascript.implicit_node_gyp` before any script of the target runs. With npm,
`gypfile: false` in the package turns that build off.

[Dependency lifecycle builds](/reference/prelude/javascript_dependencies/#dependency-lifecycle-builds)
explains how to approve scripts.
