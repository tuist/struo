# `swift_package_dependencies`

Read-only inspection of explicitly supplied legacy Swift package graph snapshots.

## Description

`swift_package_dependencies` imports a checked-in, exactly input-bound graph
snapshot and `Package.resolved`. It does not run native SwiftPM discovery,
resolution, or builds. Missing snapshots, lazy native resolution, and every
build request fail with `swift_package_native_solver_removed` and migration
guidance.

Use [`swift_package_workspace`](/reference/prelude/swift_package_workspace) for
Struo-owned package selection and compilation. This is not a drop-in Apple
linker provider: move package product relationships into `Package.swift`.

The importer accepts `Package.resolved` schemas 1, 2, and 3. It preserves
package-to-package edges as synthetic `swift_package_pin` targets. Pin names
include the canonical identity and the first available immutable state:
registry checksum, source-control revision, semantic version, branch, or
`local`. These identities support inspection, not executable build actions.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_path` | string | no | `.` | Directory containing the manifest and lock file |
| `resolved_file` | string | no | `Package.resolved` | Lock file relative to `package_path` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs supplied to the importer |
| `graph_file` | string | yes | | Checked-in legacy JSON graph, relative to `package_path`, with exact `struo_manifest`, `struo_resolved`, and `struo_inputs` bindings |
| `resolved_identities` | list&lt;string&gt; | importer-owned | `[]` | Canonical imported package identities |
| `_remote_identities` | list&lt;string&gt; | importer-owned | `[]` | Imported remote package identities |
| `_locked_pins` | list&lt;string&gt; | importer-owned | `[]` | Imported immutable package state |
| `_lazy_resolution` | bool | no | `false` | Legacy marker; `true` is rejected |

The former build attributes remain accepted for manifest compatibility only:
`vendor_path`, `allow_network`, `products`, `platform`, `minimum_os`,
`sdk_variant`, `arch`, `configuration`, `swift`, `xcode_developer_dir`,
`build_flags`, `alwayslink`, `sdk_frameworks`, `weak_sdk_frameworks`,
`sdk_dylibs`, and `linkopts`. None enables native resolution, executes a
compiler, or produces Apple linker inputs.

## Snapshot binding

Add `struo_manifest` containing the exact `Package.swift` text and
`struo_resolved` containing the exact `Package.resolved` text. Add
`struo_inputs` as a map containing every exact resolver input except
`graph_file` itself. Include every workspace-local package manifest so local
dependency edge changes invalidate the snapshot.

All bindings must match, every locked pin must appear in the snapshot, and
every unlocked node must resolve to a workspace-local path. Otherwise graph
loading fails as stale. Inspection never updates the native lock file or
executes SwiftPM.

## Dependency edges and providers

The importer populates `deps` with direct `swift_package_pin` targets.
Manifest authors do not populate this edge. Legacy provider declarations
remain in the schema for compatibility; they do not imply that builds or
Apple linking are supported. The `build` verb remains addressable only
to return its structured migration diagnostic.

## Inspection example

```toml
[[target]]
name = "Packages"
kind = "swift_package_dependencies"
srcs = ["Package.swift", "Package.resolved", "swiftpm-dependencies.json"]

[target.attrs]
graph_file = "swiftpm-dependencies.json"
```

Query the snapshot with `struo query targets`. Do not attach this legacy
target to an Apple consumer or build it. Continue with the
[Swift Packages guide](/guide/graph/swift-packages) to migrate to the
graph-owned workspace workflow.

## Upstream contracts

The importer follows Swift Package Manager's
[`ResolvedPackagesStore`](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageGraph/ResolvedPackagesStore.swift)
lock-file model and legacy
[`ShowDependencies`](https://github.com/swiftlang/swift-package-manager/blob/main/Sources/Commands/PackageCommands/ShowDependencies.swift)
snapshot format. Struo does not invoke that command.
