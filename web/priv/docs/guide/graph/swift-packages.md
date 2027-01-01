# Build Swift Packages

When you edit a Swift test, you can reuse the unchanged modules it needs. Struo reads those dependencies from `Package.swift` on a Mac with Xcode.

SwiftPM can be faster on a clean build or after a local edit. Compare both on your project, including a fresh checkout that can reuse results from CI.

::: cards
- checkup_list [Try a Swift package](/reference/prelude/swift_package_workspace): Run the package's tests and compare the build with your usual Swift workflow.

  Help me try Struo on a Swift package. Read https://struo.run/docs-markdown/guide/graph/swift-packages for the exact steps and experimental limits. Check Xcode and swift-tools-version compatibility first.

  Build-tool plugins run without a sandbox and can read my environment variables. Ask before downloading dependencies. Review plugins in the package and its dependencies and get my approval before running them, including through a build or test. If you can't inspect a plugin, stop and tell me why.

  Build and run the package's own tests. Use the documented graph inventory to get target names rather than assuming query targets works for Swift packages. Repeat the build and report cache reuse, test totals, and executable bundle paths if present. Compare with the existing Swift workflow where safe.

  Keep changes local and preserve Package.swift and dependency pins. Do not update packages, publish, deploy, push, or change shared infrastructure without approval. Show any diff and verification gaps.
:::

<!-- reference -->

## Prerequisites

You need a Mac with Xcode. Check which Swift it uses:

```sh
xcrun swift --version
```

That version must support the `swift-tools-version` in your `Package.swift`.
Struo builds packages for Apple platforms, macOS unless you
[choose another](#choose-a-platform).

## Start from an existing project

### Build and test

The first build downloads dependencies and can run their [build-tool plugins](#build-tool-plugins)
with access to your environment variables. Check that you trust the plugins in
your package and its dependencies before you build. From the directory that
holds `Package.swift`, run:

```sh
struo build
struo test
```

Run the build again to see which steps Struo can reuse.

`struo test` runs your package's own tests. Add `--all` to include the tests of
your dependencies.

### Run an executable

Struo puts each Swift executable in an app bundle, not in `.build/debug`. Run the
program inside it:

```text
.struo/out/<target>/<Name>.app/Contents/MacOS/<Name>
```

`struo build` prints the path. Swift files in the package's `Snippets/` directory
are built as programs too. Executables written only in C are not.

### Build or test one target

Struo prints each [target](/guide/concepts#target)'s name as it builds. A name
ends with the package and the target, such as
`SwiftPackageGraph_0123456789abcdef_Hello_HelloTests`. List them all with
[`jq`](https://jqlang.org):

```sh
struo --format json build swift_package --graph-inventory \
  | jq -r '.graph_inventory.targets[] | select(.kind | startswith("apple_")) | .id'
```

Then pass a name to `struo build` or `struo test`. The names stay the same between
builds.

`struo query targets` and `struo query affected-tests` don't work with Swift
packages yet. They stop with an error instead of showing part of the list. To run
only the tests a change can affect, pass the changed files to `struo test`:

```sh
struo test --changed-path Sources/Hello/Hello.swift
```

## Manage dependencies

Keep adding and updating dependencies in `Package.swift` and with
`swift package`.

### Local packages

Struo follows `.package(path:)` dependencies, including the packages those depend
on. The path must be inside the directory where you run Struo. If your package
depends on a sibling directory, name both in a `struo.star` in their parent
directory:

```starlark
workspace(projects = ["MyApp", "MyLibrary"])
```

Then run Struo from the parent:

```sh
struo -C .. build
```

### Remote packages

Commit `Package.resolved` so that every build uses the same versions. Struo
follows the versions in it and never changes the file. When a version is missing
or no longer fits, Struo chooses one for that build only. Run
`swift package resolve` or `swift package update` to change the file.

Struo downloads public packages over HTTPS. It can't yet use SSH URLs,
repositories or registries that need a login, signed registry packages, or
mirrors. If you depend on one of these, copy the package into your repository and
use `.package(path:)`, or keep building with `swift build`.

### Traits

Struo applies the traits your package and its dependencies ask for, and follows
the same rules as Swift Package Manager. There is nothing to configure.

## Build-tool plugins

Struo compiles and runs the build-tool plugins your package uses. A plugin runs
directly on your computer, with your environment variables and without a sandbox,
every time its target is built. Only use plugins you trust.

Struo doesn't run command plugins. Keep running those with `swift package`.

## Choose a platform

Add a `struo.star` next to `Package.swift` to build for another Apple platform:

```starlark
swift_package_workspace(
    name = "swift_package",
    srcs = ["Package.swift"],
    platform = "ios",
    minimum_os = "17.0",
    resolver_inputs = [
        "Package.swift",
        "Package.resolved",
        "Sources/**/*",
        "Tests/**/*",
        "Plugins/**/*",
        "Macros/**/*",
        "**/Package.swift",
        "**/Package.resolved",
    ],
)
```

`resolver_inputs` lists the files Struo reads to find your targets. Add any other
directory that holds sources. The
[`swift_package_workspace` reference](/reference/prelude/swift_package_workspace)
lists every setting.

## Use another Swift toolchain

Struo uses the Swift that Xcode selects, and ignores a `.swift-version` file. To
use a toolchain you installed next to Xcode, name its bundle identifier:

```sh
TOOLCHAINS=your.toolchain.bundle.identifier xcrun swift --version
TOOLCHAINS=your.toolchain.bundle.identifier struo build
```

Xcode still provides the linker and the SDK.

## Explicit modules and dependency checks

To fail the build when a file imports a module its target doesn't depend on, add
these settings to the `swift_package_workspace` target:

```starlark
explicit_modules = True,
dependency_check = "error",
```

See [Explicit modules and dependency checks](/guide/graph/apple#explicit-modules-and-dependency-checks).

## Keep swift commands

Pass Swift arguments through `struo swift --` to use Struo for supported builds and tests.

Struo handles debug builds and full test runs of the package in the current
directory. It also accepts `-q`, `-c debug`, and `--package-path .`. Everything
else goes to the real `swift`, including release builds, test filters, and
`swift package`.

```sh
struo swift -- test
```

## Migrate legacy dependency targets

If your `struo.star` contains a `swift_package_dependencies` target, builds
fail with `swift_package_native_solver_removed`. To fix it:

1. Change its kind to `swift_package_workspace`.
2. Remove `graph_file`, `vendor_path`, `products`, `allow_network`, and
   `build_flags`.
3. Declare the products you use in `Package.swift`.

The new target builds the package. It can't be listed in the `deps` of an Apple
target you declared by hand, so move that relationship into `Package.swift` too.

## Target kinds

Struo turns your package into these kinds. You need their pages only to look up a
setting:

- [`swift_package_workspace`](/reference/prelude/swift_package_workspace) for the
  whole package.
- [`apple_library`](/reference/prelude/apple_library) for libraries.
- [`apple_application`](/reference/prelude/apple_application) for executables.
- [`apple_test_bundle`](/reference/prelude/apple_test_bundle) for tests.

## Next steps

- [Run Tests](/guide/graph/testing): find out why a test failed, or run a single
  one.
- [Xcode Projects](/guide/graph/apple/xcode): build an app that uses your
  package.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
