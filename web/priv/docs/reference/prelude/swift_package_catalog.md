# `swift_package_catalog`

A `swift_package_catalog` lists the products and tests of a Swift package once their
dependencies are resolved.
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) creates it, and its
Apple dependencies do the compiling. You don't declare it yourself. It has no attributes you can
set.

Print a package that has one:

```sh
struo query example swift_package_catalog swift-package-workspace-native-project
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `apple_linkable`, `apple_test_bundle`, `native_linkable` | The package's products and tests |

## Providers and verbs

The target emits `swift_package_catalog`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
