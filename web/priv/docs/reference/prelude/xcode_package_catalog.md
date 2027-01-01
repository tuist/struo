# `xcode_package_catalog`

An `xcode_package_catalog` lists the products and tests of an Xcode project once its Swift
packages are resolved. [`xcode_workspace`](/reference/prelude/xcode_workspace) creates it, and
its Apple dependencies do the compiling. You don't declare it yourself. It has no attributes you
can set.

Print a starter that declares one:

```sh
struo query example xcode_package_catalog xcode-package-catalog
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `apple_linkable`, `apple_test_bundle`, `native_linkable` | The project's products and tests |

## Providers and verbs

The target emits `xcode_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
