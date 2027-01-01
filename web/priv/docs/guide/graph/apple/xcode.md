# Build Xcode Projects

Keep editing your project in Xcode without maintaining a second build description. On a Mac with Xcode, Struo can read your `.xcodeproj` or `.xcworkspace` and reuse unchanged parts of the build.

## Prerequisites

You need a Mac with Xcode. Check that its Swift compiler is selected:

```sh
xcrun --find swiftc
```

Struo compiles the project itself instead of calling `xcodebuild`. It downloads
Swift packages, but it doesn't run other package managers or setup scripts. If
your project uses CocoaPods or downloads prebuilt libraries, run `pod install` or
your setup script first.

## Start from an existing project

Go to the directory that holds your `.xcodeproj` or `.xcworkspace`. You don't
need a `struo.star`.

### List the targets

```sh
struo query targets
```

An app with a few modules looks like this:

```text
targets:
  xcode (xcode_workspace) [build]
    tool xcode: xcrun
  Client (apple_application) [build, run]
  BrowserKit (apple_library) [build]
  Tabs (apple_library) [build]
  ResourceBundle (apple_resource_bundle) [build]
  ClientTests (apple_test_bundle) [build, test]
```

`xcode` is the whole project. The others are your Xcode
[targets](/guide/concepts#target), with the commands each one accepts in
brackets.

`struo query` can't list a project that uses Swift packages, and says that its
targets are not known yet. Building and testing still work, so continue with the
next step. This command builds the project and prints the names:

```sh
struo --format json build xcode --graph-inventory \
  | jq -r '.graph_inventory.targets[] | "\(.id) (\(.kind))"'
```

### Build and test

```sh
struo build
struo test
```

`struo build` builds your apps, or every library when the project has no app. Run
it again without changing anything and Struo reports cache hits.

`struo test` runs the project's own tests. Add `--all` to include the tests of
your dependencies.

### What Struo caches for Xcode compilation

When you run `struo build` twice, Struo can reuse compiled targets whose inputs
haven't changed. Struo runs the compiler itself, so a build in Xcode doesn't
populate Struo's cache. To reuse results from another Mac,
[share a cache](/guide/infrastructure#share-results-across-machines).

If you edit one file and want to skip recompiling the rest of its library,
see [Reuse Swift objects between edits](#reuse-swift-objects-between-edits).

### Build, run, or test one target

Use the name Xcode shows. Struo builds that target and what it depends on:

```sh
struo build BrowserKit
struo test ClientTests
struo run --visible Client
```

`struo run` opens a macOS app on your Mac and an iOS app in a simulator. It
doesn't launch apps on a physical device.

If your projects are in subdirectories,
[name them](/guide/graph/ecosystems#name-projects-in-subdirectories) and run Struo
from the root. Each one then has its own name, such as `mobile/ios/xcode`.

## Configure the seed

Add a `struo.star` when you want to choose a different project, build
configuration, or SDK.

### Declare the seed explicitly

This declares the whole project as one target, which Struo calls the seed:

```starlark
xcode_workspace(
    name = "App",
    srcs = ["App.xcodeproj/project.pbxproj"],
    project = "App.xcodeproj",
)
```

You need it when a directory holds several projects, or several workspaces. Struo
then prints the exact lines to add for each candidate. To declare a project in a
subdirectory, put the nested path in `project`, as in
`project = "ios/App.xcodeproj"`.

List only text files in `srcs`, such as `project.pbxproj`, `.xcconfig`, and
`.xcscheme`. A pattern that matches an image or another binary file stops the
project from loading.

### Work from a workspace

Point `project` at an `.xcworkspace` to include every project it references:

```starlark
xcode_workspace(
    name = "App",
    srcs = [
        "App.xcworkspace/contents.xcworkspacedata",
        "App.xcodeproj/project.pbxproj",
    ],
    project = "App.xcworkspace",
)
```

Struo skips a referenced project that isn't on disk, such as `Pods.xcodeproj`
before `pod install`. If targets are missing from the list, check that first.

### Choose settings

```starlark
project = "App.xcodeproj",
configuration = "Release",
sdk_variant = "device",
```

- `configuration` is the Xcode build configuration. The default is `Debug`.
- `sdk_variant` is `simulator`, the default, or `device`. macOS ignores it.
- `xcode_developer_dir` selects a specific Xcode installation.

The [`xcode_workspace` reference](/reference/prelude/xcode_workspace) lists the
rest, including overrides for single build settings.

Tests use the configuration of your scheme's Test action, as they do in Xcode. If
it differs from the one you build with, you see a second copy of some targets,
such as `App_Test`. When several schemes test the same bundle with different
configurations, Struo uses the project's configuration. Set `configuration` to
use one configuration for everything.

## Manage Swift packages

Struo builds the local and remote Swift packages your project uses. Commit
`Package.resolved` so that everyone gets the same versions. Struo reads the file
and never changes it, so add and update packages in Xcode.

If you drag a local package folder into Xcode, Struo follows that reference
even when the folder sits beside the app. Put `struo.star` in their common
parent. For example, if `Client/Client.xcodeproj` references `../BrowserKit`,
declare `workspace(projects = ["Client"])` in the parent and run
`struo build Client/Client` there. You don't have to list `BrowserKit` separately.

[Swift Packages](/guide/graph/swift-packages#remote-packages) says which package
sources Struo can download.

## Script build phases

Struo runs your Run Script phases during `struo build`, in the order that code
generation, resources, and packaging need them. It skips phases marked for
installation only.

Declare every input and output of a phase in Xcode, including file lists. Struo
can then skip the script when nothing changed. It runs a script every time when
a declaration is missing, an input is outside the workspace, or you turn off
dependency analysis for the phase.

If you set **Dependency File** on a Run Script phase, Struo runs that phase on
every build. The script can discover more inputs as it runs and list them in
the `.d` file. Reusing a result based only on the declared inputs could miss
an edit to one of those files. Later steps can still reuse unchanged outputs.

Scripts receive the usual Xcode variables, such as `SRCROOT`,
`BUILT_PRODUCTS_DIR`, and the
[`SCRIPT_INPUT_FILE_*` and `SCRIPT_OUTPUT_FILE_*` variables](https://developer.apple.com/documentation/xcode/running-custom-scripts-during-a-build).
The directories are Struo's, not Xcode's derived data, so don't hard-code
`DerivedData` paths.

If a phase uses a file list that a tool generates, such as CocoaPods, run the tool
before you build. If a target mixes several copy phases and scripts whose exact
order matters, check the built app. Struo keeps the broad order, not every
position.

### Give a phase a tool or library

If a phase needs something that isn't installed on the Mac, [declare it](/guide/tools) and
bind it to that phase. This example uses musl, a C library. This example has an `App.xcodeproj` with a target named `App`. Under
**App → Build Phases**, add a Run Script phase named `Generate greeting`, with
`$(DERIVED_FILE_DIR)/Generated.swift` as its output file.

Save this as `struo.star` next to the project. `bind` names the target and the phase
that needs the library:

```starlark
xcode_workspace(
    name = "Project",
    srcs = ["App.xcodeproj/project.pbxproj"],
    bind = {"App": {"Generate greeting": {"MUSL_ROOT": "musl"}}},
    project = "App.xcodeproj",
)

system_dependency(name = "musl", package = "musl-1.2.5-x86_64-linux")
```

Use this script for the phase:

```sh
set -eu
test -s "$MUSL_ROOT/lib/libc.a"
echo 'public let generatedGreeting = "Found libc.a"' > "$SCRIPT_OUTPUT_FILE_0"
```

Save the project and build the target:

```sh
struo build App
```

The script stops the build when it can't find the library, so a finished build has
used it. Other phases don't receive `MUSL_ROOT`.

A bound phase runs isolated, without your `PATH` or other environment
variables, so this script uses only shell built-ins. Bind every tool the
phase calls. To give a dependency to the same phase in every target, use
`*` as the target name. An entry for a specific target overrides the `*`
entry for the same variable.

## Check the result against Xcode

Compare the built app with Xcode's before you rely on it. Two cases differ:

- A watch app embedded in an iOS app needs a Copy Files phase to its `Watch`
  directory. A target dependency alone builds the watch app without embedding
  it.
- Struo skips a target that has no source files, such as an extension made only
  of scripts.

When a project contains a product type Struo doesn't know, it stops with
`xcode_product_type_unsupported` and names the target. Build that project with
Xcode, or [declare the targets you need](/guide/graph/apple).

## Keep xcodebuild commands

Pass Xcode build arguments through `struo xcodebuild --` to use Struo for the builds it supports.

Struo handles a plain build that names a `-configuration` and a scheme with the
same name as a target. The configuration must match the one Struo uses, `Debug`
unless you changed it. Everything else goes to Xcode's own `xcodebuild` with the
same arguments, including tests, archives, destinations, and custom build
settings.

```sh
struo xcodebuild -- -project Client.xcodeproj -scheme Client -configuration Debug build
```

## Find undeclared imports

To fail the build when a file imports a module its target doesn't depend on, add
these settings to the `xcode_workspace` target:

```starlark
explicit_modules = True,
dependency_check = "error",
```

See [Explicit modules and dependency checks](/guide/graph/apple#explicit-modules-and-dependency-checks).

## Reuse Swift objects between edits

For local development on a Mac, add this to `struo.star` to let Swift reuse
object files inside a library after a source edit:

```starlark
local_execution_state(enabled = True, max_size = "2GiB")
```

Builds in a sandbox compile as before. The setting applies to the whole workspace.
Struo keeps [stateful results and their dependents](/reference/manifest#local-execution-state)
out of the remote cache.

Swift-only libraries and frameworks qualify when Struo emits objects and the
module in separate steps using batch mode and `-Onone`. Swift decides which
files need recompiling. Explicit modules, bridging headers, compiler plugins,
coverage and unrecognized Swift flags keep the ordinary build.

For frameworks targeting macOS, Struo can also skip module emission when
you edit only function bodies. For example, you can replace an expression
with several statements. Struo still rebuilds the changed object and links
the framework.

Struo uses Xcode's SwiftSyntax to check functions at file scope and direct
members of structs, classes, enums and extensions. It excludes generic
functions, opaque result types and bodies with local types, nested functions
or conditional compilation. Changes to signatures, default arguments or
documentation outside the body require fresh emission, as do edits to files
with attributes or macro expansions. Struo compiles the checker once per
eligible framework and caches it across edits. The first build pays the
compilation cost. If SwiftSyntax is unavailable or the saved module,
documentation, ABI metadata or header fails verification, Struo runs the
compiler as usual.

If a file changes twice in the same second or you restore an old timestamp,
Struo discards the affected compiler state rather than risk using an old object.

## Debug information

A debugger finds your source files when you start it from the root of the
workspace. From another directory, tell LLDB where the root is:

```text
settings set target.source-map . /path/to/workspace
```

If LLDB can't evaluate an expression because it can't find a module, add the
product's framework and module directories to `target.swift-framework-search-paths`
and `target.swift-module-search-paths`.

## Use a repository on computers without Xcode

On Linux, or on a Mac without Xcode, `struo query targets` lists the project as
not loaded. The rest of the repository still builds. `struo build` skips the Xcode
project with a warning when there is something else to build, and fails when you
name it.

## Target kinds

| Xcode product | Struo target kind |
| --- | --- |
| Application, application extension | [`apple_application`](/reference/prelude/apple_application) |
| Framework | [`apple_framework`](/reference/prelude/apple_framework) |
| Static library, static framework | [`apple_library`](/reference/prelude/apple_library) |
| Unit and interface test bundle | [`apple_test_bundle`](/reference/prelude/apple_test_bundle) |
| Resource-only bundle | [`apple_resource_bundle`](/reference/prelude/apple_resource_bundle) |
| Referenced `.xcframework` | [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) |

## Next steps

- [Run Tests](/guide/graph/testing): find out why a test failed, or run a single
  one.
- [Use Struo in CI](/guide/ci): let CI and your team reuse each other's builds.
- [Apple Apps and Libraries](/guide/graph/apple): sign and distribute a macOS
  app, or describe an app without an Xcode project.
