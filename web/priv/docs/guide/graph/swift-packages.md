# Build Swift Packages

Build, test, and cache Swift Package Manager packages with Struo by reading
`Package.swift` directly, with no `struo.toml` and no migration step.

The experimental Swift package importer evaluates native manifests, then
selects dependency versions and encodes native-compatible `Package.resolved`
proposals in Struo. Swift Package Manager does not choose the dependency graph.
Struo compiles the settled targets directly as Apple targets. Xcode package
integration uses the same graph-owned selection and lowering path.

Clang targets use the C and C++ language standards declared in `Package.swift`.
When the manifest leaves a standard unspecified, the compiler uses its default.
Clang targets also honor named warning suppressions declared with `disableWarning`.

## Prerequisites

Install Xcode and its command-line tools, then verify the selected Swift
toolchain:

```sh
xcrun --find swift
xcrun swift --version
```

Struo selects the Swift compiler through `xcrun`. A Swiftly `.swift-version`
file does not change that selection. If a package requires a separately
installed Swift toolchain, select its bundle identifier for the build:

```sh
TOOLCHAINS=your.toolchain.bundle.identifier struo build
```

Check the selection with `TOOLCHAINS=your.toolchain.bundle.identifier xcrun
swift --version`. The selected compiler must support the package's
`swift-tools-version`. A toolchain installed beside Xcode supplies the compiler,
macros, and Swift Testing, while Xcode still supplies the linker and SDK.

If a first-party Apple target does not build yet, start with the
[Apple guide](/guide/graph/apple). Package problems are easier to diagnose once
the compiler, SDK, linker, and code signing work.

## Start from an existing project

### Build and test

Struo recognizes `Package.swift` automatically. From the package directory:

```sh
struo build
struo test
```

Struo supplies a `swift_package_workspace` seed and derives first-party
libraries, executables, macros, binary targets, and tests. Discovery skips the
generated `.build` and `.swiftpm` directories and does not write `struo.toml`.

Binary targets become
[`apple_xcframework_import`](/reference/prelude/apple_xcframework_import)
targets, or
[`apple_artifact_bundle_import`](/reference/prelude/apple_artifact_bundle_import)
targets when their path or download URL names a static library
`.artifactbundle`.

Swift executable products, including those Swift Package Manager infers from an
`executableTarget` with Swift sources, are built as `apple_application` targets.
When the package contains a test module, the synthesized `<PackageName>PackageTests`
product takes precedence over an implicit executable with the same name.
C-only implicit executable products are not built. `struo build`
produces `<Name>.app/Contents/MacOS/<Name>` rather than the bare `<Name>`
binary that `swift build` writes to `.build/debug`. The bundle lets a test
target `@testable import` the executable by running hosted in it, and it
carries the executable target's resources. Run the tool from inside the bundle.

Swift files under the root package's `Snippets/` directory build as separate
command-line executables. Each links the package's exported library modules.

`struo build` selects the package when it is the only discovered build root.
`struo test` runs first-party test bundles only. Use `struo test --all` when
you want the complete resolved test graph, including dependencies' tests.

Package targets are named `<catalog>_<Package>_<Target>`, where the catalog is
the `SwiftPackageGraph_…` target of the package seed. Pass one of those names
to `struo build` or `struo test` to build or test a single target. This works
on a fresh checkout: Struo resolves the package first and then selects the
target. `struo query targets` lists the names once a build has settled the
graph.

### Keep swift commands

Struo can sit behind the `swift` command for one package. Add this
[mise](https://mise.jdx.dev/) wrapper, then run `mise reshim` and activate mise
in the shell that starts the build:

```toml
[wrappers.swift]
command = "struo"
args = ["swift", "--"]
```

Struo routes the default debug build and test forms into its graph:

```sh
swift build
swift test
```

`swift build` builds the package and its resolved products. `swift test`
discovers first-party tests and schedules them through the same test planner
as `struo test`, with one worker. If the package declares no tests, it builds
the products instead. `-q` or `--quiet`, `-c debug` or `--configuration debug`,
and `--package-path .` are also supported.

Supported build and test forms resolve dependencies through the Struo graph,
including packages without an existing lockfile. A graph loading or resolution
error fails the command instead of falling back to the native package manager.
An ambiguous package selection requires an explicit `struo build` or
`struo test` target.

Every other request, including release builds, filters, package subcommands,
plugins, and a package path outside the current directory, invokes the system
`swift` with its original arguments and exit status.

To troubleshoot without mise, call the compatibility command directly and put
the separator before the Swift Package Manager arguments:

```sh
struo swift -- test
```

## Manage dependencies

### Local packages

Local path dependencies inside the workspace are followed transitively,
including sibling packages and shared dependencies reached through several
products. An entirely local graph needs no `Package.resolved`. Struo evaluates
its manifests and settles dependency traits without a native resolve command.

A `.package(path:)` dependency outside the workspace root fails graph loading
with `swift_package_path_outside_workspace` instead of omitting that package's
products. Run Struo from a directory that contains both packages, for example
`struo -C ..` from a package whose sibling it depends on.

### Remote packages

Struo reads `Package.resolved` as a preference for compatible existing pins.
It observes Git references, evaluates candidate manifests and reconciles the
complete active constraint and trait closure in its graph. Missing or stale
pins trigger Struo's selection algorithm, never `swift package resolve`.
Immutable revision-pinned source trees are cached independently of compilation.

Builds leave the source lockfile unchanged. The selection emits proposed native
lock bytes, or an explicit absent-lock state when no remote packages remain.
Guarded publication of these proposals is not yet integrated into the importer.
Do not treat an immutable proposal as an update to the source lockfile.
Executable manifests read live source paths, not an immutable captured view.
Even an unchanged final source digest cannot prove which bytes evaluation read
if a declaration changed and was then restored. Source publication remains
unavailable for executable discovery until that input provenance can be verified.

Native configuration locations come from a Foundation probe run with the same
Swift executable and environment as manifest evaluation. Struo does not infer
the native home, library or cache directory from its own process's `HOME`.
An explicit `HOME` is required to keep the probe and evaluator environments
stable. Configuration inspection is uncached and does not authorize lockfile
publication or durable affected-test exclusions.

Struo checks configuration for every evaluated package directory, including
acquired and local dependencies. Native mirror mappings and configuration paths
with symbolic-link ancestors are currently unsupported. Manifest evaluation
disables automatic resolution, SCM-to-registry transformation, keychain lookup
and ambient netrc discovery. Credential-dependent registry access fails rather
than silently delegating selection or declaration rewriting to SwiftPM.

### Static native lock proposals

`swift_package_lock_update` offers a separate, bounded publication path using
the same native `Package.swift` and `Package.resolved` files. It parses captured
declaration bytes in Starlark and never executes a Swift manifest. Every selected
dependency's manifest must pass the same parser before a proposal is emitted.

```toml
[[target]]
name = "lock-update"
kind = "swift_package_lock_update"
srcs = ["Package.*"]
```

Build `lock-update` to produce native lock bytes, when dependencies remain, and
`publication-requirements.json` in its output directory. This record has
`status = "blocked"`; it is not an apply-authorized source transaction.
It retains the captured declaration/configuration/lock preimages and shallow
package membership needed for a future guarded publication path. No build,
cache restoration or source-edit command applies this record.

Native compatibility currently requires isolated native configuration.
Observed external mirror overrides and shared configuration reject generation.
That generation-time check cannot certify apply-time equivalence: external
configuration or environment could change afterward. Publication stays blocked
until generic read-only external-file and environment preconditions can be
validated at apply time. This is separate from executable replay authority.

The grammar accepts Swift tools versions 5.0 through 5.10 and 6.0 through 6.4. It requires
the tools-version header on the first line, `import PackageDescription` on the
second, and one literal `let package = Package(...)` declaration. Supported
fields are `name`, `products`, `dependencies` and `targets` in native order.
Library and executable products require literal name and target lists. Targets
and test targets accept literal names and string dependency lists. Source-control
dependencies accept canonical HTTPS or absolute `file:///` repository URLs with
literal `from:` versions or `.exact`, `.branch` and `.revision` requirements.
Explicit file repositories are acquired at immutable Git revisions; they do
not authorize manifest reads of arbitrary absolute paths.

Tools 5.0/5.1 retain every declared package dependency. For tools 5.2 and newer,
the parser preserves products, local target edges and test targets so transitive
selection follows exported products and excludes test-only package edges.
Every non-test target must be reachable from an explicit product: ambiguous
implicit executable products require source discovery and are rejected. The
candidate uses Swift 6.4 compatibility; this does not select or install a compiler.

This deliberately excludes tools versions newer than 6.4, traits, aliases, registry
dependencies, local path dependencies, alternate version-specific manifests,
workspace SwiftPM configuration, toolchain-specific Git tags, additional imports, variables, interpolation,
conditions and arbitrary calls. Text uses ASCII and LF line endings, with no
string escapes. Repository URL components use ASCII letters, digits, dots,
underscores and hyphens, without empty or parent components. Unsupported input
fails rather than falling back to executable discovery.

Git dependencies declared with a local repository URL are also checked out at
their pinned revision. These differ from `.package(path:)` dependencies, which
use the working source directory directly and do not have a lockfile pin.

Experimental registry acquisition reads native registry mappings, validates
release metadata and archive checksums, and selects versions in Struo.
Signed releases, signer history, credentials and unsupported unsigned policies
fail closed rather than delegating resolution to Swift Package Manager.
Mutable Git-reference observation currently supports
anonymous HTTPS and absolute local repositories; SSH and credentialed
transports are not yet supported.

There is no initialization step:

```sh
struo build
```

A first build can access the network for Git references and selected sources.
`dependency_cache_only = true` requires retained reference observations and
cached immutable sources. It does not make executable manifest evaluation
replayable. Change `dependency_refresh_identity` to authorize a fresh reference
observation rather than silently changing a retained answer.

### Traits

Struo applies package traits requested by dependencies, including traits that
enable other traits and conditional requests. An explicit empty trait list
disables defaults for that dependency declaration; requests from other packages
are combined according to Swift Package Manager's rules.

## Explicit modules and dependency checks

Add `explicit_modules = true` to the `swift_package_workspace` seed's
attributes to build modules as separate cacheable actions. Optional
`dependency_check = "error"` checks source imports against declared package
dependencies. Struo propagates both settings through the resolved package
graph, while `Package.swift` remains the source of target and dependency
declarations. See
[explicit Apple modules](/guide/graph/apple#explicit-modules-and-dependency-checks)
for requirements and limits.

## Build-tool plugins

Struo plans build-tool plugins itself. It compiles each plugin once against
the selected toolchain's plugin library, tells it about the package graph
Struo resolved, and runs the prebuild and build commands it declares. Swift
Package Manager does not resolve or build anything for the plugin, so the
plugin sees the dependency versions the rest of the build uses. The
[`swift_package_build_tools`](/reference/prelude/swift_package_build_tools)
reference lists what a plugin is not yet told.

Exported command plugins do not block building the rest of the package. Run
them through Swift Package Manager; Struo does not invoke them.

## Limitations

- Executable manifest evaluation is uncached, read-only and network-denied.
  Its ambient reads are not yet isolated enough for retained graph replay.
  Read-only target and affected-test queries fail with an incomplete-graph
  diagnostic rather than reporting a partial closure, including after a build.
- Complete dependency source trees precede executable manifest evaluation.
  Independent package workspaces can compile concurrently. In Xcode workspaces,
  native targets without unresolved package edges can build while package
  selection continues, except when per-test coverage requires combined lowering.
  Package builds still wait for all relevant constraints and traits to settle.
- Source lock publication, signed registry support and selected plugin planning
  remain unavailable. Static lock candidates have the narrower grammar and
  isolated-configuration prerequisite described above.
- When an Xcode project scans for local package products, unreadable manifests
  such as templates with placeholders are skipped with a warning. Manifests the
  graph references must still load.

## Target kinds

- [`swift_package_workspace`](/reference/prelude/swift_package_workspace): the
  package seed and its complete contract.
- [`swift_package_plugin`](/reference/prelude/swift_package_plugin): one
  compiled build-tool plugin.
- [`swift_package_build_tools`](/reference/prelude/swift_package_build_tools):
  build-tool plugin commands.
- [`swift_package_dependencies`](/reference/prelude/swift_package_dependencies)
  and [`swift_package_pin`](/reference/prelude/swift_package_pin): legacy
  checked-in snapshot inspection only. Native discovery and delegated builds
  are no longer supported.
- Derived targets use the [Apple target kinds](/guide/graph/apple#target-kinds).

### Migrate legacy dependency targets

Replace `kind = "swift_package_dependencies"` with
`kind = "swift_package_workspace"` to derive build targets from `Package.swift`.
Remove `graph_file`, `vendor_path`, `products`, `allow_network`, `build_flags`
and other delegated-build-only settings. Declare product relationships in
`Package.swift`; the workspace seed derives their compile and link dependencies.
It is not a drop-in linker provider for an existing Apple target's `deps`.

Legacy checked-in snapshots remain available for read-only inspection, with
their exact manifest, lockfile and resolver-input bindings validated. Building
the legacy target, omitting its snapshot, or requesting lazy native resolution
fails with `swift_package_native_solver_removed` and a migration repair.
Neither `allow_network = true` nor a vendored scratch tree enables a native
solver or native build fallback.

## Next steps

- [Apple](/guide/graph/apple): declare Apple targets directly and ship
  applications.
- [Xcode Projects](/guide/graph/apple/xcode): build an Xcode project that
  depends on these packages.
- [Testing and Scheduling](/guide/graph/testing): select and report test runs.
