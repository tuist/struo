# `swift_package_dependencies`

A `swift_package_dependencies` shows a Swift package graph that was saved to a file in an older
version of Struo. It can only be queried: every build fails with
`swift_package_native_solver_removed` and points to the replacement. Don't declare one in a new
project. [`swift_package_workspace`](/reference/prelude/swift_package_workspace) selects the
versions and builds the package.

## Example

```starlark
swift_package_dependencies(
    name = "Packages",
    srcs = ["Package.swift", "Package.resolved", "swiftpm-dependencies.json"],
    graph_file = "swiftpm-dependencies.json",
)
```

```sh
struo query targets
```

To migrate, follow the [Swift Packages page](/guide/graph/swift-packages). Move the products
that Apple targets used into `Package.swift`, because this target does not link into them.

Print the complete starter, with its source files. It is for `struo query targets` only:
`struo build` fails on it, as on every target of this kind.

```sh
struo query example swift_package_dependencies swift-package-dependencies-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | no | `.` | Directory containing the manifest and lock file |
| `resolved_file` | string | no | `Package.resolved` | Lock file relative to `package_path` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs supplied to the importer |
| `graph_file` | string | no |  | Loading fails without it. Checked-in legacy JSON graph, relative to `package_path`, with exact `struo_manifest`, `struo_resolved`, and `struo_inputs` bindings |
| `resolved_identities` | list&lt;string&gt; | no | `[]` | Package identities, filled in by Struo |

Old manifests may still contain these attributes, which have no effect: `vendor_path`,
`allow_network`, `products`, `platform`, `minimum_os`, `sdk_variant`, `arch`, `configuration`,
`swift`, `xcode_developer_dir`, `build_flags`, `alwayslink`, `sdk_frameworks`,
`weak_sdk_frameworks`, `sdk_dylibs`, and `linkopts`.

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `swift_package_pin` | The saved packages the project depends on directly. Struo fills this in |

## Providers and verbs

The target emits `swift_package_dependencies`, `apple_linkable`, and `apple_module`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `binary`, `swiftmodule` |

The providers and output groups are left over from the time when this kind could build. None of
them has a value now.

## The saved graph

The file holds the output of Swift Package Manager's old `show-dependencies` command, plus three
entries that tie it to your files:

- `struo_manifest`: the exact text of `Package.swift`.
- `struo_resolved`: the exact text of `Package.resolved`, in schema 1, 2, or 3.
- `struo_inputs`: a map with the exact text of every other resolver input except `graph_file`.
  Include the manifest of every local package, so that a change to its dependencies is noticed.

Loading fails when a text differs, when a locked pin is missing from the graph, or when a
package without a pin is not in the workspace. Struo never changes the lockfile or runs Swift
Package Manager.

Each package becomes a [`swift_package_pin`](/reference/prelude/swift_package_pin). Its name
contains the package identity and the first of these that exists: registry checksum, revision,
version, branch, or `local`.

## Sources

- [`ResolvedPackagesStore`](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageGraph/ResolvedPackagesStore.swift)
  defines the lockfile.
- [`ShowDependencies`](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/Commands/PackageCommands/ShowDependencies.swift)
  defines the saved graph.
