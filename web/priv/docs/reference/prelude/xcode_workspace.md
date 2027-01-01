# `xcode_workspace`

Xcode project seed.

## Description

Reads an existing Xcode project or workspace and lowers every native target it
finds into the Apple target kinds, so Struo compiles and tests the project
directly. The `.xcodeproj` remains the source of truth: targets, build
settings, and file membership are read from it rather than restated in
`struo.star`.

`PROJECT_NAME` expands to the owning project's name, including when a workspace
contains several projects. Products using it retain their native module names.

Shared frameworks and libraries with `SDKROOT = auto` are compiled separately
for the consumer platforms listed in `SUPPORTED_PLATFORMS`. Each copy retains
the framework's module and product names, evaluates SDK-specific settings, and
uses separate generated-file and build-output directories. Direct builds of
the original target keep its default platform.

When resolving compiler settings such as `HEADER_SEARCH_PATHS`, `$(SRCROOT)`
defaults to the directory containing the `.xcodeproj`. A relative `SRCROOT`
override is resolved from that directory, while `$(PROJECT_DIR)` still names
the project directory. Relative Objective-C bridging header paths resolve
from the project directory as well. If a bridging header imports a file by
its project-relative path, such as `#include "Vendor/Value.h"`, include
`$(SRCROOT)` in `HEADER_SEARCH_PATHS`. Struo tracks header files under
the search directories, including new files that shadow earlier results.
Struo tracks direct directory links and the headers they lead to inside the
workspace. If a search directory contains an indirect link or a directory
link outside the workspace or into `.git` or `.struo`, Struo recompiles
instead of reusing a potentially stale result. Narrow the search path to
avoid recompiling for unrelated links.

In build setting references, `$(NAME:default=value)` and
`${NAME:default=value}` use the fallback when `NAME` is undefined or evaluates
to an empty value. Both setting names and fallbacks can contain nested
references. Expanded values do not introduce new `:default=` operators.

In shell script phases, `$(SOURCE_ROOT)` defaults to the directory containing
the `.xcodeproj`, like `$(SRCROOT)`. A project or target can override
`SOURCE_ROOT`. Struo expands both settings when it
tracks declared inputs and outputs, including file list paths and entries.
During the phase, `SCRIPT_INPUT_FILE_LIST_0`, `SCRIPT_OUTPUT_FILE_LIST_0`
and subsequent numbered variables point to temporary lists of absolute paths.
Struo uses Ruby to write these lists where the script runs. macOS includes
Ruby. Remote workers need `/usr/bin/ruby`.
Struo skips blank lines and comments, preserves order and duplicates, and leaves
the original files unchanged.

If a script generates a Swift file in Compile Sources, declare the file as an
output of that phase. Struo compiles it after the script runs. Test bundles
can import XCTest or Swift Testing entirely from generated Swift files. For
libraries and frameworks that do this, set `ENABLE_TESTING_SEARCH_PATHS = YES`
so the compiler can find both frameworks and expand `@Test` on a clean build.

If a shell script phase has a missing file list or unresolved input or output
paths, Struo can still load the project and build unrelated targets, but
refuses to run that phase. This prevents a later path
from taking the unresolved path's numbered `SCRIPT_INPUT_FILE_*` or
`SCRIPT_OUTPUT_FILE_*` slot.

Struo runs a script phase with a nonempty `dependencyFile` (`dependency-file`
in JSON projects) on every build. It skips both local and shared cache lookup
and does not publish the phase's result for reuse.

`SWIFT_ACTIVE_COMPILATION_CONDITIONS` accepts strings and arrays whose entries
can contain multiple conditions. Struo keeps quoted text together in Swift and
Clang definitions. It evaluates matching definitions at each project, target,
and xcconfig layer before expanding `$(inherited)`. A simulator-only target
assignment can append to the project definitions without changing device builds.

`LIBRARY_SEARCH_PATHS` supplies ordered `-L` options before `OTHER_LDFLAGS`.
Quoted paths stay together, and relative paths resolve from the project
directory. A workspace library selected by name is a link input; changing a
shadowed or unrelated archive does not invalidate that link. Keep custom
archives in the workspace for cache tracking, and list directories explicitly
instead of using recursive `/**` search paths. For remote execution, use real
search directories and relative archive symlinks that stay inside the workspace.

Struo passes `LD_RUNPATH_SEARCH_PATHS` to the linker in order and leaves
dyld-relative paths such as `@executable_path/../../Frameworks` unchanged.
For Xcode applications, app extensions, and command-line tools, Struo
does not add a framework runpath when the setting is unset.

`build_settings` supplies native command-line overrides after project, target,
and xcconfig settings. For example, `build_settings = { MACOSX_DEPLOYMENT_TARGET = "13.0" }`
applies the same deployment target to every lowered native target without
editing the Xcode project.

When the project doesn't set an optimization level, Struo compiles Swift with
`-O` and C, C++, and Objective-C with `-Os`, even in the `Debug` configuration.
For unoptimized debug builds, set `SWIFT_OPTIMIZATION_LEVEL` to `-Onone` and
`GCC_OPTIMIZATION_LEVEL` to `0` in that configuration.

Swift packages build as Debug when the configuration name contains `debug` or
`development`, in any letter case. With any other name they build as Release.
When a package declares a deployment target for the selected platform, Struo
uses it even if the Xcode project requires a newer OS. This lets Swift link
the compatibility libraries the package needs. Dependencies without a declared
minimum also build for the oldest OS their consumers require.

For macOS targets, `CODE_SIGNING_ALLOWED = NO` builds without the entitlements
in `CODE_SIGN_ENTITLEMENTS`. Remove the setting to test a feature that needs them.

Struo removes headers from embedded frameworks whose copy phase asks for it. Set
`REMOVE_HEADERS_FROM_EMBEDDED_BUNDLES = NO` to keep them.

`STRING_CATALOG_GENERATE_SYMBOLS = YES` generates Swift symbols from the `.xcstrings`
files of targets that have Swift sources. Catalogs inside `.lproj` directories are
skipped. Give each catalog in a target a different file name, or the project fails
to load.

Each `OTHER_SWIFT_FLAGS` list entry can contain multiple compiler arguments.
Whitespace inside double quotes stays in a single argument, and Struo removes
the grouping quotes before passing the argument to the compiler. An unquoted
reference to a list setting can contribute multiple arguments without splitting
quoted paths inside its value, including values from an `.xcconfig` file.
Scalar settings such as `EXPORTED_SYMBOLS_FILE` stay in one argument even when
their values contain spaces. Quoting a list reference also contributes its
string value as one argument.

When an explicit Clang module-map flag refers to a linked XCFramework's
framework under `$(BUILT_PRODUCTS_DIR)`, Struo points it at the selected
slice's module map. Other module-map flags keep their original expansion.

For Swift 6 targets, Struo omits `SWIFT_UPCOMING_FEATURE_*` flags for features
that Xcode considers part of the language mode. Features that still require
opt-in are passed through.

Shared schemes contribute their `SkippedTests` exclusions to lowered test
bundles. When several schemes reference the same bundle, only exclusions common
to every reference are applied, so one scheme cannot silently suppress another
scheme's tests. Referenced test plans retain their own test settings.

Loading a project needs macOS with Xcode. On another computer, the project is
reported as not loaded and the rest of the repository still builds.

The resolver reads the project file, flattens layered build
settings from the project, the target, and any `.xcconfig` includes, resolves
file references from both classic build phases and Xcode 16 file-system
synchronized groups, reads schemes to identify testable targets, replays shell
script phases as prebuild actions, and lowers Swift package dependencies into
Apple libraries.
Synchronized groups include WAV and CAF audio and OpenType and TrueType fonts
as bundle resources unless target membership excludes them.
An absolute `.bundle` reference outside the workspace is copied with its
directory structure intact when a target includes it in its Resources phase.
Listing it in the project navigator alone does not copy it.

Quoted includes can find headers from synchronized groups in the same Xcode
project by basename, even when the consuming target does not depend on the
target that owns the group. Struo tracks those headers as compiler inputs.
It does not add their directories to the search path. `USE_HEADERMAP = NO`
disables this lookup for the consuming target.
The resolver supplies `project_quote_headers` to the lowered Apple target as
an ordered list of workspace-relative header paths for this compile-only map.
`SWIFT_DISABLE_HEADERMAPS = YES` leaves the map enabled for C-family sources
but omits it from Swift compilation via `project_quote_headers_clang_only`.

For classic Xcode projects, an iOS app's Copy Files phase can embed a same-project
watchOS app product under `$(CONTENTS_FOLDER_PATH)/Watch` using the Products
Directory destination. The phase name does not matter. An explicit target
dependency alone builds the watchOS app without embedding it.

Pointing `project` at an `.xcworkspace` resolves every `.xcodeproj` the
workspace references and merges their targets into one graph, so dependencies
that cross a project boundary are wired. A referenced project that is not on
disk is skipped instead of failing the graph.

Struo compiles the project itself instead of calling `xcodebuild`, and it does
not run other dependency managers or setup scripts. Before you build, run
`pod install`, and any script that downloads prebuilt libraries.

Struo keeps resource bundles and dynamic frameworks that link Swift package
products even when their Sources phase is empty. A framework can supply a
package module to its clients even if the framework, product and module have
different names. This requires package source files. A prebuilt static
XCFramework alone does not supply the object files Xcode needs to create a
wrapper binary. Struo skips other targets without compilable sources, such as
JavaScript-only app extensions, and dependencies on them. Build a skipped
target with Xcode if you need its product.

An Xcode project at the workspace root is recognized without a `struo.star`, and
one in a subdirectory when
[`workspace(projects = [...])`](/reference/manifest#native-projects) names it. When
`project` is omitted, a single `.xcworkspace` at the top of the package is
resolved, so nested demo or tool projects it does not reference stay out of the
graph. Without one, the single top-level `.xcodeproj` is resolved. A directory
that holds only an `.xcworkspace`, with every project in a subdirectory, is
discovered as one seed for that workspace rather than one seed per project.

When an Xcode project uses a workspace-level `Package.resolved`, Struo uses its
matching pinned revisions while lowering remote Swift packages. Checksum-pinned
binary package archives download as normal cacheable dependencies instead of
being fetched while the graph loads.

Projects with multiple destination platforms receive separate package and
binary-framework targets per platform. Generated target names include the
platform when the workspace has more than one destination. Native consumers
depend on the matching variant, while package manifest parsing is shared.
If a target explicitly links an XCFramework whose selected slice provides an
imported module, Struo does not also infer a dependency on a same-named source
target. Other targets can still infer their own dependency on that source module.
If an import is the only dependency on a static XCFramework, it makes the
module available to the compiler without adding an explicit archive argument
to the link. Compiler autolinking still applies.

Swift package traits requested by dependencies are combined across the package
graph and applied to compilation, compiler settings, and optional target
dependencies. Packages referenced directly by the Xcode project enable their
default traits. Package library targets are force-loaded into whatever links
them so conformances declared in an extension survive.

See [Xcode Projects](/guide/graph/apple/xcode) for a walkthrough.

## Attributes

`explicit_modules` is a boolean, defaulting to `false`, that enables
compiler-scanned, cacheable Swift and Clang module actions.
`dependency_check` accepts `"off"` (the default) or `"error"`; checking
requires explicit modules. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks)
for native propagation, dependency errors, and current limitations.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Instrument reachable product dependencies and measure complete test bundles as atomic LLVM coverage units |
| `project` | string | no | single top-level `*.xcworkspace`, else single top-level `*.xcodeproj` | Package-relative path to the `.xcodeproj` or `.xcworkspace` |
| `configuration` | string | no | `Debug`, with test bundles built with their schemes' Test action configuration | Xcode build configuration whose settings drive target lowering. When set, it applies to test bundles too |
| `build_settings` | map&lt;string,string&gt; | no | `{}` | Native build-setting overrides applied after project, target, and xcconfig settings |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device` selection applied to lowered targets on non-macOS platforms |
| `xcode_developer_dir` | string | no | active Xcode | `DEVELOPER_DIR` override folded into lowered targets' cache keys |
| `binary_artifact_authorization_env` | string | no |  | Environment-variable name that supplies a web Authorization header while downloading private binary package archives. Its value is not recorded. |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Package-relative text globs supplied to resolution. Defaults to `srcs` when empty |
| `swift` | string | no | `swift` | Swift executable that evaluates package manifests |
| `dependency_trust_identity` | string | no | `anonymous-v1` | Name of the trust policy that saved Swift package metadata belongs to. Do not put a secret in it |
| `dependency_refresh_identity` | string | no | `initial` | Change this value to look up Swift package versions, branches, and tags again instead of reusing saved results |
| `dependency_cache_only` | bool | no | `false` | Use only saved Swift package metadata and cached sources, and fail instead of contacting their origins |
| `bind` | map&lt;string, map&lt;string, map&lt;string, string&gt;&gt;&gt; | no | `{}` | Native target name, or `*` for every target, to shell phase name to environment variable to a [system dependency](/guide/graph/system-dependencies/) target. Only the named phases see the dependency, and they run without the host `PATH`. A target entry overrides the `*` entry for the same variable. An unknown target or phase is an error that lists the nearest names |

None of these attributes are configurable by platform select. Struo reads the
files that match `resolver_inputs`, or `srcs`, as text, so do not include images
or other binary files in those patterns.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_application`, `apple_test_bundle`, `native_linkable` | Native Xcode targets lowered into Apple application, library, framework, and test targets |

References to workspace products in `BUILT_PRODUCTS_DIR` create dependencies
from both Frameworks and Copy Files phases, including install-only phases
used by generated static package projects. An explicit target dependency is
not required. In Link Binary With Libraries, Struo follows a same-project
static library’s product reference even when its archive and target names
differ. Separate references to the same built archive also work when only
one target produces that path. A Copy Files entry alone does not link that
archive. A test bundle can link a library directly without also linking
the private static libraries of its frameworks.

Graph reproductions retain generated package projects and empty checkout
source placeholders under `Tuist/.build`, while omitting unrelated package
repositories, downloaded artifacts, and compiled-output caches.

## Lowering

| Xcode product type | Emitted target kind |
| --- | --- |
| Application, iMessage app, App Clip, watch app | [`apple_application`](/reference/prelude/apple_application) |
| App extension | [`apple_application`](/reference/prelude/apple_application) with `application_extension` |
| Framework | [`apple_framework`](/reference/prelude/apple_framework) |
| Static framework, static or dynamic library | [`apple_library`](/reference/prelude/apple_library) |
| Unit test and interface test bundle | [`apple_test_bundle`](/reference/prelude/apple_test_bundle) |
| Bundle | [`apple_resource_bundle`](/reference/prelude/apple_resource_bundle) |
| Referenced `.xcframework` | [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) |
| Remote binary Swift package target | [`archive_download`](/reference/prelude/archive_download), then [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) |

## Providers

The target emits `xcode_workspace`. The lowered targets emit the providers of
their own kinds, so downstream targets depend on them normally.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

Building the seed builds application roots, or every non-test product in a
library-only project. Resolver metadata selects first-party test bundles for
targetless `struo test`. Lowered targets can also be built, run, and tested
individually by name.

When one test bundle declares another as a target dependency, Struo builds
the prerequisite first through `build_order`. The two bundles keep separate
hosts and libraries. Running the dependent bundle alone does not run the
prerequisite's tests.

App extensions build as `.appex` bundles and are embedded in their host
application's `PlugIns` directory, or `Contents/PlugIns` on macOS. Set
extension-point metadata in the extension's `Info.plist`.

When an application has packaging scripts, Struo keeps files in its bundle that
the scripts may have written. After you remove a copy phase from such an
application, run a clean build to check that the copied files are gone.

Unhosted iOS Simulator unit tests can link a prebuilt XCFramework slice and a
source-built framework with the same name without copying either into the test
bundle. Explicit Frameworks copies still select what the bundle embeds.

## Tools

| Tool | Executables |
| --- | --- |
| `xcode` | `xcrun` |

## Example

```starlark
xcode_workspace(
    name = "App",
    srcs = ["App.xcodeproj/project.pbxproj"],
    project = "App.xcodeproj",
)
```
