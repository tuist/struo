# `swift_package_workspace`

A `swift_package_workspace` turns a Swift package into targets that Struo builds and tests with
the Swift compiler. Struo creates it for a `Package.swift`, so you need no `struo.star`. Declare
one yourself to choose another platform or change an attribute. The
[Swift Packages page](/guide/graph/swift-packages) starts from a package you already have.

## Example

```starlark
swift_package_workspace(
    name = "swift_package",
    srcs = ["Package.swift"],
    resolver_inputs = [
        "Package.swift",
        "Package.resolved",
        "Sources/**/*",
        "Tests/**/*",
        "Plugins/**/*",
        "Macros/**/*",
        "**/Package.swift",
        "**/Package@swift-*.swift",
        "**/Package.resolved",
    ],
)
```

To list the targets Struo creates, with or without a `struo.star`:

```sh
struo --format json build swift_package --graph-inventory
```

Print the complete starter, with its source files:

```sh
struo query example swift_package_workspace swift-package-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Instrument reachable product dependencies and measure complete test bundles as atomic LLVM coverage units |
| `package_path` | string | no | `.` | Package-relative directory containing `Package.swift` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative source globs available while deriving the graph |
| `platform` | string | no | `macos` | Apple platform to compile the package for |
| `minimum_os` | string | no | `13.0` | Minimum operating system version of the targets Struo creates |
| `sdk_variant` | string | no | `simulator` | Simulator or device software development kit selection; ignored for macOS |
| `swift` | string | no | `swift` | Swift executable that evaluates package manifests; the default is paired with the selected Swift compiler |
| `dependency_trust_identity` | string | no | `anonymous-v1` | Name of the trust policy that saved dependency metadata belongs to. Do not put a secret in it |
| `dependency_refresh_identity` | string | no | `initial` | Change this value to look up dependency versions, branches, and tags again instead of reusing saved results |
| `dependency_cache_only` | bool | no | `false` | Use only saved dependency metadata and cached sources, and fail instead of contacting their origins |
| `xcode_developer_dir` | string | no |  | Specific Xcode developer directory |
| `explicit_modules` | bool | no | `false` | Find and cache the modules each file imports as separate actions |
| `dependency_check` | string | no | `off` | `off`, or `error` to reject imports that `deps` does not declare. Needs `explicit_modules` |
| `package_name` | string | no | generated | Name from `Package.swift`, shown in reports. Struo sets it. Don't write it |

See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) for
`explicit_modules` and `dependency_check`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_application`, `apple_executable`, `apple_linkable`, `apple_test_bundle`, `native_linkable`, `swift_package_catalog` | The package's products and tests. Struo fills this in |

## Providers and verbs

The target emits `swift_package_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The targets that Struo creates from the package make the actual products.

## What Struo creates

Struo evaluates `Package.swift` with the selected Swift toolchain and creates Apple targets for
the package's libraries, executables, macros, binary targets, and tests. The manifest decides
the products, dependencies, source layout, compiler settings, resources, and platforms.

- **Executables** become Apple application bundles, and the program is an output beside the
  bundle. Struo also puts your own executables beside test bundles, as Swift Package Manager
  does for tests that start them. An executable without a declared product is built only when it
  has Swift sources.
- **Libraries** are linked completely, as Swift Package Manager does. Otherwise the linker would
  drop a file that only adds a protocol conformance, and the conformance would be missing at run
  time.
- **Products with several targets** bring all of them, even when one has the same name as the
  product.
- **Plugins** run for the targets that use them. A plugin product is not built on its own.

On macOS, manifests are evaluated with the host's SDK even when the package is compiled for
another Apple platform.

Discovery skips `.build` and `.swiftpm`. Versioned manifests such as `Package@swift-6.2.swift`
count as manifests, and a change to one selects the affected tests.

## Sources and resources

When a target declares no path, Struo looks in the directories that Swift Package Manager
searches, including `Source/<target>`.

With Swift tools 5.3 or later, Struo finds asset catalogs, interface files, and Core Data models
without a resource declaration. With 5.9 or later it also finds string catalogs. They go into
the package's resource bundle, and `Bundle.module` works. Your own resource rules, source lists,
and exclusions come first.

- Under `process`, asset catalogs compile to `Assets.car`, and ordinary files are placed flat in
  the bundle. Localized files keep their language directory, and compiled resource bundles keep
  their structure.
- Under `copy`, directories keep their contents.
- Paths must stay inside the package. With Swift tools 6.0 or later they may leave the target's
  directory.

## Package versions

Struo selects versions itself and prefers those in `Package.resolved`. When the file is missing,
or a pin is missing or no longer fits, Struo selects a version for that build and leaves the
file unchanged. Commit `Package.resolved` to keep every build on the same versions, and change
it with `swift package resolve` or `swift package update`.

Local packages in the workspace need no lockfile. Struo includes theirs too, once per identity.
The remote dependencies of a local package use the root package's versions.

Struo reads registries from `.swiftpm/configuration/registries.json` and checks each archive
against the registry's checksum. An unsigned registry package gives a warning, or an error when
your Swift Package Manager settings forbid it.

These fail with an error: SSH URLs, repositories and registries that need a login, signed
registry packages, and configured mirrors. Copy such a package into the workspace and depend on
it with `.package(path:)`.

With remote dependencies, `struo query targets` and `struo query affected-tests` stop with an
error instead of showing part of the graph. List targets with the command in the
[example](#example), and run only the affected tests with `struo test --changed-path <path>`.

## Package traits

Traits follow `Package.swift`. Struo enables the root package's default traits, combines the
traits that all packages request from a dependency, and adds the traits that those enable. A
dependency with its own trait list does not get that package's defaults, and an empty list
enables none. A conditional request applies when any of its required traits is on. Traits affect
compilation conditions, compiler settings, and optional dependencies, also in macros.

## Speed

- For a remote Git dependency pinned to a commit, Struo evaluates `Package.swift` once and reuses
  the answer in later builds. It evaluates a manifest again each time when the manifest reads files
  or environment variables, has versions for several Swift releases, belongs to a local package,
  or when you set `swift` to another compiler.
- Versions pinned in `Package.resolved` are checked at the same time. When that fails, Struo tries
  them one by one, without changing the result.
- A library compiles with one compiler job per ten Swift files, and at most eight. An explicit
  `-j` setting wins. The number doesn't depend on the computer, so computers with different
  processors share results.

Struo hides compiler warnings in dependencies that come from Git or a registry, as Swift Package
Manager does. The root package and packages added with `.package(path:)` keep their own settings.

## Sources

- [Swift Package Manager](https://www.swift.org/documentation/package-manager/) defines package
  manifests, products, and target metadata.
- [`dump-package` documentation](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Usage.md)
  describes the package metadata command used during graph loading.
