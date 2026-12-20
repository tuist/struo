# `swift_package_workspace`

Native Swift Package Manager workspace seed.

## Description

`swift_package_workspace` reads `Package.swift` through Swift Package Manager
and lowers first-party libraries, executables, macros, binary targets, and
tests into the existing Apple target kinds. The package manifest remains
authoritative for products, target dependencies, source layout, compiler
settings, resources, and platform constraints.

When a target does not use the default `Sources/<target>` layout, Struo asks
Swift Package Manager for the computed target path, including layouts such as
`Source/<target>`. Explicit paths remain authoritative.

On macOS, package manifests are evaluated with the host SDK, even when package
targets are compiled for another Apple platform. Compilation actions select
the destination SDK independently.

Asset catalogs, interface files, and Core Data models are discovered without
explicit resource declarations for Swift tools 5.3 and later. String catalogs
are discovered for Swift tools 5.9 and later. These resources generate
`Bundle.module` accessors and are processed into the package resource bundle.
Explicit resource rules, source declarations, and exclusions take precedence.
Asset catalogs under `process` rules compile into `Assets.car`; directories
under `copy` rules retain their original contents. Relative resource paths are
normalized before processing or copying and must stay inside the package. With
Swift tools 6.0 or later, declarations can name resources outside the target's
directory but inside the package.
Ordinary files under `process` directories are flattened into the resource
bundle, matching Swift Package Manager. Localized files retain their language
directory and compiled resource bundles retain their own structure.

The resolved package name becomes the display label in generic run reporting.
The reporting layer reads resolver metadata and does not identify this target
kind by name.

Swift executable products, including implicit products with Swift sources, are
linked into Apple application bundles. The executable is a declared build
output alongside the bundle metadata. C-only implicit executables are not
build roots. Exported plugin products are not standalone build roots;
build-tool plugins still run for the targets that use them.
First-party package executables are also built and staged beside test bundles
as runtime tools, matching SwiftPM tests that locate example commands there.

Struo discovers a workspace automatically from `Package.swift`. A repository
without `struo.toml` can therefore query and build its first-party package
targets directly. Discovery skips generated package-manager state such as
`.build` and `.swiftpm`. Versioned manifests such as `Package@swift-6.2.swift`
are included in the graph fingerprint and tracked as package manifests for
affected-test selection.

Local path dependencies within the workspace are expanded transitively and
shared package identities are deduplicated. A graph containing only local
dependencies requires no lockfile or dependency-resolution command. Remote dependencies introduced by a
local package still use the root package's resolved dependency versions.

A product can group several targets. Depending on that product includes every
target it exports, even when one target has the same name as the product.

For source-control and registry dependencies, the resolver uses
`Package.resolved` or asks Swift Package Manager to create it when it is
absent. It materializes the pinned sources and lowers their package targets
into the same Apple target kinds. Source-control packages are checked out at
the pinned revision. Registry packages are read from the archive Swift Package
Manager downloaded for the pinned version; when it is missing, the resolver runs
`swift package resolve` once to fetch it. Struo compiles those targets directly
with the selected Swift compiler. Swift Package Manager supplies manifest and
lockfile metadata, but does not build the dependency products. Any other pin
kind fails analysis with an error naming the package.

Library targets are force-loaded into whatever links them, matching how Swift
Package Manager hands the linker every object file a target produced. A source
file whose only contribution is a protocol conformance would otherwise be
dropped, and the conformance would be missing at runtime.

Package traits follow the declarations in `Package.swift`. Struo enables the
root package's defaults, combines traits requested by all packages that use a
dependency, and expands traits that enable other traits. Explicit dependency
trait lists replace that dependency declaration's defaults; an empty list
enables none. Conditional trait requests activate when any of their required
traits is enabled. The resolved traits control compilation conditions,
compiler settings, and optional target dependencies, including macro builds.

## Attributes

`explicit_modules` is a boolean, defaulting to `false`, that enables
compiler-scanned, cacheable Swift and Clang module actions.
`dependency_check` accepts `"off"` (the default) or `"error"`; checking
requires explicit modules. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks)
for native propagation, dependency errors, and current limitations.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Instrument reachable product dependencies and measure complete test bundles as atomic LLVM coverage units |
| `package_path` | string | no | `.` | Package-relative directory containing `Package.swift` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative source globs available while deriving the graph |
| `platform` | string | no | `macos` | Apple platform used when lowering package targets |
| `minimum_os` | string | no | `13.0` | Minimum operating system version for lowered targets |
| `sdk_variant` | string | no | `simulator` | Simulator or device software development kit selection; ignored for macOS |
| `swift` | string | no | `swift` | Swift Package Manager executable; the default is paired with the selected Swift compiler |
| `xcode_developer_dir` | string | no |  | Specific Xcode developer directory |
| `package_name` | string | no | generated | Display name read from `Package.swift` while resolving. This value is generated by the resolver and must not be set in a manifest. |

## Providers and verbs

The target emits `swift_package_workspace` and exposes the `build` verb.
The resolver emits the first-party Apple targets that implement the actual
build products.

## Direct use

Inspect the automatically derived graph without writing a manifest:

```sh
struo query workspace
struo query targets
```

To configure the resolver explicitly, author a seed equivalent to:

```toml
[[target]]
name = "swift_package"
kind = "swift_package_workspace"
srcs = ["Package.swift"]

[target.attrs]
resolver_inputs = [
  "Package.swift",
  "Package.resolved",
  "Sources/**/*",
  "Tests/**/*",
  "Plugins/**/*",
  "Macros/**/*",
  "**/Package.swift",
  "**/Package.resolved",
]
```

The legacy
[`swift_package_dependencies`](/reference/prelude/swift_package_dependencies)
kind supports only read-only inspection of bound snapshots, not Apple linker
products. Move package product relationships into `Package.swift` when
migrating to this workspace kind.

## Sources

- [Swift Package Manager](https://www.swift.org/documentation/package-manager/)
  defines package manifests, products, and target metadata.
- [`dump-package` documentation](https://github.com/swiftlang/swift-package-manager/blob/main/Documentation/Usage.md)
  describes the package metadata command used during graph loading.
