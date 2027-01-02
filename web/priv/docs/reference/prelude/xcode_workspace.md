# `xcode_workspace`

An `xcode_workspace` turns the targets of an Xcode project or workspace into targets that Struo
compiles and tests itself, without calling `xcodebuild`. The `.xcodeproj` stays the source of
truth. Struo creates this target for an Xcode project in the workspace root, so you need no
`struo.star`. Declare one yourself to choose a configuration, override build settings, or change
another attribute. [Xcode Projects](/guide/graph/apple/xcode) starts from a project you already
have.

## Example

```starlark
xcode_workspace(
    name = "App",
    srcs = ["App.xcodeproj/project.pbxproj"],
    project = "App.xcodeproj",
)
```

Loading a project needs macOS with Xcode. On another computer, Struo reports the project as not
loaded and still builds the rest of the repository.

Print the complete starter, with its source files:

```sh
struo query example xcode_workspace xcode-workspace-native-project
```

There are two more starters. `xcode-generated-source-e2e` has a shell phase that generates Swift
source. `xcode-workspace-new-format` has the JSON project file of Xcode 27.2, `project.xcproj`,
instead of `project.pbxproj`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Instrument reachable product dependencies and measure complete test bundles as atomic LLVM coverage units |
| `project` | string | no | single top-level `*.xcworkspace`, else single top-level `*.xcodeproj` | Package-relative path to the `.xcodeproj` or `.xcworkspace` |
| `configuration` | string | no | `Debug`, with test bundles built with their schemes' Test action configuration | Xcode build configuration whose settings Struo uses. When set, it applies to test bundles too |
| `build_settings` | map&lt;string,string&gt; | no | `{}` | Native build-setting overrides applied after project, target, and xcconfig settings |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device` for the targets Struo creates. Ignored for macOS |
| `xcode_developer_dir` | string | no | active Xcode | Xcode developer directory to use instead. Part of the cache key |
| `binary_artifact_authorization_env` | string | no |  | Environment-variable name that supplies a web Authorization header while downloading private binary package archives. Its value is not recorded. |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Package-relative text globs supplied to resolution. Defaults to `srcs` when empty |
| `swift` | string | no | `swift` | Swift executable that evaluates package manifests |
| `dependency_trust_identity` | string | no | `anonymous-v1` | Name of the trust policy that saved Swift package metadata belongs to. Do not put a secret in it |
| `dependency_refresh_identity` | string | no | `initial` | Change this value to look up Swift package versions, branches, and tags again instead of reusing saved results |
| `dependency_cache_only` | bool | no | `false` | Use only saved Swift package metadata and cached sources, and fail instead of contacting their origins |
| `bind` | map&lt;string, map&lt;string, map&lt;string, string&gt;&gt;&gt; | no | `{}` | Native target name, or `*` for every target, to shell phase name to environment variable to a [system dependency](/guide/tools) target. Only the named phases see the dependency, and they run without the host `PATH`. A target entry overrides the `*` entry for the same variable. An unknown target or phase is an error that lists the nearest names |
| `explicit_modules` | bool | no | `false` | Find and cache the modules each file imports as separate actions |
| `dependency_check` | string | no | `off` | `off`, or `error` to reject undeclared imports. Needs `explicit_modules` |

None of these attributes accept `select()`. Struo reads the files that match `resolver_inputs`,
or `srcs`, as text, so leave images and other binary files out of those patterns. See
[explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) for the last two.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_application`, `apple_executable`, `apple_test_bundle`, `native_linkable`, `xcode_workspace` | The targets Struo creates from the project. Struo fills this in |

## Providers and verbs

The target emits `xcode_workspace`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The targets that Struo creates emit the providers of their own kinds, so other targets depend on
them as usual. `struo build` on this target builds the applications, or every product except
tests in a project that has only libraries. `struo test` without a target name runs the
project's test bundles. You can also build, run, and test each target by its name.

Struo needs `xcrun` from Xcode.

## What each Xcode target becomes

Each Xcode target becomes a target of a Struo kind:

| Xcode product type | Struo kind |
| --- | --- |
| Application, iMessage app, App Clip, watch app | [`apple_application`](/reference/prelude/apple_application) |
| App extension | [`apple_application`](/reference/prelude/apple_application) with `application_extension` |
| Framework | [`apple_framework`](/reference/prelude/apple_framework) |
| Static framework, static or dynamic library | [`apple_library`](/reference/prelude/apple_library) |
| Unit test and interface test bundle | [`apple_test_bundle`](/reference/prelude/apple_test_bundle) |
| Bundle | [`apple_resource_bundle`](/reference/prelude/apple_resource_bundle) |
| Referenced `.xcframework` | [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) |
| Remote binary Swift package target | [`archive_download`](/reference/prelude/archive_download), then [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) |

Struo reads the project file, the build settings of the project and the target with every
included `.xcconfig`, file references from build phases and from Xcode 16's synchronized groups,
and the schemes. Shell script phases run as actions before the target that owns them compiles,
and Swift packages become Apple libraries.

Struo skips targets without sources it can compile, such as an app extension that has only
JavaScript, and dependencies on them. Build those with Xcode. It keeps resource bundles and
dynamic frameworks that link Swift package products even when their Sources phase is empty. Such
a framework can provide a package's module under another name, as long as the package comes as
source. A prebuilt static XCFramework is not enough, because it lacks the object files Xcode
needs to make the wrapper.

## Which project Struo loads

Struo recognizes a project in the workspace root without a `struo.star`, and one in a
subdirectory when [`workspace(projects = [...])`](/reference/manifest#native-projects) names it.

Without `project`, Struo takes the single `.xcworkspace` at the top of the package, and
otherwise the single `.xcodeproj` there. Nested demo or tool projects that the workspace does
not reference stay out. A directory with only an `.xcworkspace`, and its projects in
subdirectories, counts as one project.

A workspace brings in every `.xcodeproj` it references as one graph, with the dependencies
between them. A referenced project that is not on disk is skipped. `PROJECT_NAME` is the name of
the project that owns the target.

Struo does not run other dependency managers or setup scripts. Run `pod install`, and any script
that downloads prebuilt libraries, before you build.

## Configuration and optimization

`build_settings` has the last word, after the project, target, and `.xcconfig` settings. For
example, `build_settings = {"MACOSX_DEPLOYMENT_TARGET": "13.0"}` gives every target the same
deployment target without editing the project.

When the project sets no optimization level, Struo compiles Swift with `-O` and C, C++, and
Objective-C with `-Os`, even in `Debug`. For debug builds without optimization, set
`SWIFT_OPTIMIZATION_LEVEL` to `-Onone` and `GCC_OPTIMIZATION_LEVEL` to `0` in that
configuration.

Shared frameworks and libraries with `SDKROOT = auto` are compiled once per platform that uses
them and that `SUPPORTED_PLATFORMS` lists. Each copy keeps its module and product names,
evaluates the settings for its own SDK, and has its own output directories. Building the
original target directly uses its default platform.

## Build settings

### References and defaults

`$(NAME:default=value)` and `${NAME:default=value}` use the default when `NAME` is undefined or
empty. Names and defaults can contain other references. A `:default=` inside an expanded value
has no special meaning.

### Search paths and headers

- `$(SRCROOT)` is the directory that contains the `.xcodeproj`, and a relative `SRCROOT` starts
  there. `$(PROJECT_DIR)` always names the project directory. Relative paths to bridging headers
  start at the project directory too.
- When a bridging header imports a file by its path in the project, such as
  `#include "Vendor/Value.h"`, add `$(SRCROOT)` to `HEADER_SEARCH_PATHS`.
- Struo tracks the headers under the search directories, including new files that hide earlier
  ones, and follows direct links to directories inside the workspace. When a search directory
  contains an indirect link, or a link that leaves the workspace or enters `.git` or `.struo`,
  Struo recompiles every time. Narrow the path to avoid that.
- A quoted include also finds headers from synchronized groups of the same project by file name,
  without a target dependency. Struo tracks them as inputs. `USE_HEADERMAP = NO` turns this off
  for a target, and `SWIFT_DISABLE_HEADERMAPS = YES` turns it off for Swift only. In queries,
  these headers are `project_quote_headers` and `project_quote_headers_clang_only` on the Apple
  target.

### Compiler flags

- An entry of `SWIFT_ACTIVE_COMPILATION_CONDITIONS` can hold several conditions, and quoted text
  stays together. Struo picks the matching definition in each project, target, and `.xcconfig`
  layer before it expands `$(inherited)`, so a setting for the simulator only can add to the
  project's conditions without changing device builds.
- An entry of `OTHER_SWIFT_FLAGS` can hold several arguments. Text in double quotes stays one
  argument without the quotes. An unquoted reference to a list adds its items as separate
  arguments, and a quoted one adds them as one.
- Settings with a single value, such as `EXPORTED_SYMBOLS_FILE`, stay one argument even with
  spaces.
- For Swift 6 targets, Struo leaves out `SWIFT_UPCOMING_FEATURE_*` flags for features that are
  part of the language mode, and passes the others.
- A Clang module map flag for a linked XCFramework under `$(BUILT_PRODUCTS_DIR)` points at the
  module map of the selected slice. Other module map flags keep their value.

### Linker settings

- `LIBRARY_SEARCH_PATHS` become `-L` options, in order, before `OTHER_LDFLAGS`. Quoted paths
  stay together, and relative paths start at the project directory.
- A workspace library that the linker selects by name is an input. Changing another archive with
  the same name that is not selected does not link again. Keep custom archives in the workspace,
  and list directories instead of recursive `/**` paths. For remote execution, use real
  directories and relative links that stay in the workspace.
- `LD_RUNPATH_SEARCH_PATHS` go to the linker in order, with paths such as
  `@executable_path/../../Frameworks` unchanged. Struo adds no framework path of its own to
  applications, app extensions, and command-line tools that do not set it.

### Other settings

- `CODE_SIGNING_ALLOWED = NO` builds a macOS target without the entitlements in
  `CODE_SIGN_ENTITLEMENTS`. Remove the setting to test a feature that needs them.
- Struo removes headers from embedded frameworks when the copy phase asks for it.
  `REMOVE_HEADERS_FROM_EMBEDDED_BUNDLES = NO` keeps them.
- `STRING_CATALOG_GENERATE_SYMBOLS = YES` generates Swift symbols from the `.xcstrings` files of
  targets with Swift sources. Catalogs inside `.lproj` directories are skipped. Two catalogs of
  one target must have different file names, or the project does not load.

## Script phases

A phase gets its inputs and outputs the way Xcode passes them. `$(SOURCE_ROOT)` is the directory
that contains the `.xcodeproj`, like `$(SRCROOT)`, unless the project or the target overrides it.
`SCRIPT_INPUT_FILE_LIST_0`, `SCRIPT_OUTPUT_FILE_LIST_0`, and the numbers after them name
temporary files with absolute paths, in their original order and without blank lines or comments.
Your own list files stay as they are. Struo writes these lists with Ruby, which macOS includes. A
remote worker needs `/usr/bin/ruby`.

When a script generates a Swift file that is in Compile Sources, declare the file as an output of
the phase, and Struo compiles it after the script runs. Generated files can be the only ones that
import XCTest or Swift Testing. For a library or framework that does this, set
`ENABLE_TESTING_SEARCH_PATHS = YES`, so that a clean build finds both frameworks and expands
`@Test`.

When a phase lacks a file list, or has input or output paths that Struo cannot resolve, the
project still loads and other targets still build, but that phase does not run. Otherwise a later path could take the wrong numbered
`SCRIPT_INPUT_FILE_*` or `SCRIPT_OUTPUT_FILE_*` variable.

A phase with a `dependencyFile` (`dependency-file` in JSON projects) runs in every build, and
its result is never cached.

When an application has packaging scripts, Struo keeps files in its bundle that the scripts may
have written. After you remove a copy phase from such an application, run a clean build to check
that the copied files are gone.

## Dependencies between targets

A reference to a product in `BUILT_PRODUCTS_DIR` creates a dependency, from the Frameworks phase
and from Copy Files phases, including phases that run only for installs. No explicit target
dependency is needed. In Link Binary With Libraries, Struo follows a reference to a static
library of the same project even when the archive and the target have different names, or when
another reference names the same archive and only one target makes it. A Copy Files entry alone
does not link the archive.

A test bundle can link a library directly without also linking the private static libraries of
its frameworks. Unhosted iOS Simulator tests can link a prebuilt XCFramework and a framework
built from source with the same name, and Struo copies neither into the test bundle unless a
phase says so.

## Resources, extensions, and watch apps

Synchronized groups add WAV and CAF audio, and OpenType and TrueType fonts, as bundle resources
unless target membership excludes them. A `.bundle` outside the workspace is copied with its
directories when a target has it in its Resources phase. Listing it in the project navigator is
not enough.

App extensions build as `.appex` bundles in the host application's `PlugIns` directory, or
`Contents/PlugIns` on macOS. Put the extension point's metadata in the extension's `Info.plist`.

In classic projects, a Copy Files phase can embed a watchOS app of the same project under
`$(CONTENTS_FOLDER_PATH)/Watch` with the Products Directory destination. The name of the phase
does not matter. A target dependency alone builds the watchOS app without embedding it.

## Tests

Test bundles leave out the tests that shared schemes list in `SkippedTests`. When several
schemes use a bundle, Struo leaves out only the tests that all of them skip, so one scheme
cannot hide another's tests. Test plans keep their own settings.

When one test bundle has another as a target dependency, Struo builds that one first. The
bundles keep separate hosts and libraries, and running the first does not run the other's tests.

## Swift packages

Struo uses the revisions in the workspace's `Package.resolved` and downloads binary packages
with a checksum as ordinary cached dependencies. Packages build as Debug when the
configuration's name contains `debug` or `development`, in any letter case, and as Release
otherwise.

When a package declares a minimum OS for the platform, Struo uses it even if the Xcode project
requires a newer one, so that Swift links the compatibility libraries the package needs.
Dependencies without a minimum build for the oldest OS their consumers need.

A project with several destination platforms gets separate package and XCFramework targets per
platform, with the platform in their names. Each consumer depends on the one that fits.

Traits that dependencies request are combined across the package graph and apply to compilation,
compiler settings, and optional dependencies. Packages that the project references directly use
their default traits. Package libraries are linked completely, so that protocol conformances in
extensions survive.

When a target links an XCFramework whose slice provides an imported module, Struo does not also
infer a dependency on a source target with the same name. Other targets still can. When an
import is the only thing that refers to a static XCFramework, the compiler sees the module, but
Struo adds no archive to the link. The compiler's own automatic linking still applies.

## Graph reproductions

`struo query graph-repro` keeps generated package projects and empty placeholders for package
sources under `Tuist/.build`. It leaves out unrelated package repositories, downloaded
artifacts, and compiler caches.
