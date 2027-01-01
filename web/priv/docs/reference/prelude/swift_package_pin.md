# `swift_package_pin`

A `swift_package_pin` is one locked package in a saved Swift package graph, so that queries can
show it. [`swift_package_dependencies`](/reference/prelude/swift_package_dependencies) creates
one for each package. You don't declare it yourself, and it cannot be built into anything. To
build packages, use [`swift_package_workspace`](/reference/prelude/swift_package_workspace).

Print a starter that creates some. `struo query targets` shows them, and `struo build` fails on
the starter, because packages in a saved graph can't be built:

```sh
struo query example swift_package_pin swift-package-dependencies-minimal
```

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `identity` | string | yes | Canonical lowercase Swift package identity |
| `package_name` | string | no | Package display name from the resolved graph |
| `source_kind` | string | no | `remoteSourceControl`, `registry`, or `localSourceControl` |
| `location` | string | no | Registry, source-control, or local package location |
| `version` | string | no | Locked semantic version |
| `revision` | string | no | Locked source-control revision |
| `branch` | string | no | Locked source-control branch |
| `checksum` | string | no | Locked registry checksum |
| `checkout_path` | string | no | Workspace-relative checkout path reported by Swift Package Manager |

Packages from source control keep their version, revision, and branch. Registry packages also
keep their checksum. The name of a local package ends in `local`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `swift_package_pin` | Locked transitive package dependencies |

## Providers and verbs

The target emits `swift_package_pin`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The provider repeats the locked identity and lists the packages it depends on directly.

## Sources

- Swift Package Manager's
  [`ResolvedPackagesStore`](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageGraph/ResolvedPackagesStore.swift)
  defines the fields.
