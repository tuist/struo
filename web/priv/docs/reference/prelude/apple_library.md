# `apple_library`

An `apple_library` compiles Swift, Objective-C, C, and C++ sources into a static library and a module
that other Apple targets import. Declare one for each module of an app. For a library loaded at run
time, use [`apple_framework`](/reference/prelude/apple_framework).

## Example

```starlark
apple_library(
    name = "AppCore",
    srcs = ["Sources/**/*.swift", "Sources/**/*.m"],
    platform = "ios",
    minimum_os = "17.0",
    archs = ["arm64", "x86_64"],
    sdk_frameworks = ["UIKit"],
    enable_modules = True,
    exported_headers = ["include/AppCore.h"],
)
```

Print a complete starter, with its source files:

```sh
struo query example apple_library apple-library-minimal
struo query example apple_library apple-library-with-objc
```

Building needs macOS with Xcode, or Linux with Swift and xtool.
[Build iOS Applications on Linux](/guide/graph/apple/linux) lists what works there.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform such as `ios`, `macos`, `tvos`, `watchos`, or `visionos` |
| `minimum_os` | string | no |  | Minimum supported OS version (deployment target) |
| `explicit_modules` | bool | no | `false` | Find the Swift and Clang modules each file needs and cache them one by one. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) |
| `dependency_check` | string | no | `off` | `error` fails when code imports a module that isn't in `deps`. Needs `explicit_modules` |
| `target_sdk_version` | string | no | `minimum_os` | SDK version to compile for |
| `sdk_variant` | string | no | `"simulator"` | `simulator` or `device`. Ignored on macOS (always `macosx`) |
| `archs` | list&lt;string&gt; | no | `[]` | Target architectures (`arm64`, `x86_64`, `arm64e`, `arm64_32`). Empty means ARM64 for iOS devices on Linux, and otherwise the architecture of the computer. Several are compiled separately and combined with `lipo` |
| `mac_catalyst` | bool | no | `false` | Build for Mac Catalyst, as `<arch>-apple-ios<minOS>-macabi`. Needs `platform = "macos"` |
| `module_name` | string | no | target name | Name of the compiled module |
| `xcode_developer_dir` | string | no |  | Developer directory of Xcode, or of xtool's Darwin SDK on Linux. Defaults to the active Xcode, or to the registered `darwin` Swift SDK on Linux. Changing it builds again |
| `headers` | list&lt;string&gt; | no | `[]` | Public or private C, C++, and Objective-C headers |
| `exported_headers` | list&lt;string&gt; | no | `[]` | Headers made available to dependent targets |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories made available to dependent targets |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories used only while compiling this target |
| `private_headers` | list&lt;string&gt; | no | `[]` | Private header files required while compiling this target |
| `resources` | list&lt;string&gt; | no | `[]` | Files and directories to put in the resource bundle |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Directories that keep their own name inside the bundle |
| `resource_bundle_name` | string | no |  | Name of the resource bundle. Struo adds `.bundle` when it is missing |
| `resource_bundle_id` | string | no |  | Bundle identifier of the resource bundle |
| `bridging_header` | string | no |  | Objective-C header that Swift sources can use |
| `prefix_header` | string | no |  | Header included before every C, C++, and Objective-C source |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang compiler flags |
| `per_source_clang_flags` | map&lt;string, string&gt; | no | `{}` | Clang flags by source path, each a list written as JSON |
| `per_source_language` | map&lt;string, string&gt; | no | `{}` | Clang language (`c`, `objective-c`, `c++`, or `objective-c++`) keyed by source path, overriding the language the file extension implies. Struo sets it for files whose type in an Xcode project differs from their extension |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions for both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions |
| `enable_testing` | bool | no | `false` | Compile Swift with testability enabled for dependent tests |
| `binary_swift_plugins` | list&lt;string&gt; | no | `[]` | Prebuilt Swift macro programs, each as `<executable>#<module>` |
| `project_quote_headers` | list&lt;string&gt; | no | `[]` | Headers that sources can include by file name alone, as `#include "Name.h"`. Relative to the workspace root |
| `project_quote_headers_clang_only` | bool | no | `false` | Offer those headers to Clang and not to Swift |
| `swift_testing` | bool | no | `false` | Compile sources that import the Swift Testing framework |
| `xctest_support` | bool | no | `false` | Compile sources that import the XCTest framework |
| `library_evolution` | bool | no | `false` | Emit stable Swift module interfaces for binary compatibility |
| `enable_modules` | bool | no | `false` | Emit a `module.modulemap` and `.hmap` from `exported_headers` and pass `-fmodules` to Clang |
| `emit_dsym` | bool | no | `false` | Write debug information, so that programs using the library can produce a `.dSYM` |
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | Apple SDK frameworks linked by name, propagated transitively |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | Apple SDK frameworks linked weakly, propagated transitively |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | Apple SDK dynamic libraries linked by name, propagated transitively |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags, propagated transitively |
| `alwayslink` | bool | no | `false` | Link all of this library into the program, even the parts no symbol refers to |
| `exported_deps` | list&lt;string&gt; | no | `[]` | Targets from `deps` whose modules the users of this library can import too |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the library is built and before resources are processed, in order |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the resource bundle is assembled and before it is signed, in order |
| `modulemap` | string | no |  | Module map you wrote, to use instead of a generated one |
| `modulemap_headers` | list&lt;string&gt; | no | `[]` | Headers that module map names, including those of private submodules |
| `auxiliary_modulemaps` | list&lt;string&gt; | no | `[]` | Additional Clang module maps referenced by this module's public Swift interface |

The three `_actions` attributes hold entries in the
[build action format](/reference/prelude/apple_application#build-action-format). Struo sets
`_declared_deps`.

These attributes don't accept `select()`: `platform`, `sdk_variant`, `archs`, `mac_catalyst`,
`module_name`, `dependency_check`, `binary_swift_plugins`, `project_quote_headers`,
`project_quote_headers_clang_only`, `per_source_clang_flags`, `per_source_language`,
`resource_bundle_name`, `resource_bundle_id`, `prebuild_actions`, `prepackage_actions`, and
`postbuild_actions`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_resource`, `apple_swift_plugin`, `native_linkable`, `apple_generated_files` | Libraries, resources, native linkables, compiler plugins, or generated package files consumed by this library |
| `build_tools` | `apple_executable` | Host executables built before the library without being linked into it |
| `modulemap_products` | `apple_linkable` | Frameworks of an Xcode project whose module maps the compiler reads, without linking them |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

A [`swift_macro`](/reference/prelude/swift_macro) in `deps` is found automatically. Targets that use the
library can use the macros it declares too.

## Providers

The target emits `apple_linkable` and `apple_module`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `binary`, `swiftmodule`, `generated_sources` |

## Outputs

| Output | Location |
| --- | --- |
| Static archive | `.struo/out/<target>/<module_name>.a` |
| Swift module | `.struo/out/<target>/<module_name>.swiftmodule` (single arch) or `.swiftmodule/<arch>.swiftmodule` (universal) |
| Swift doc | `.struo/out/<target>/<module_name>.swiftdoc` or `.swiftmodule/<arch>.swiftdoc` |
| ObjC interop header | `.struo/out/<target>/<module_name>-Swift.h` |
| Modulemap | `.struo/out/<target>/module.modulemap` (when `enable_modules = True`) |
| Header map | `.struo/out/<target>/<module_name>.hmap` (when `enable_modules = True`) |
| Resource bundle | `.struo/out/<target>/<resource_bundle_name>.bundle` (when `resource_bundle_name` is set) |
| Per-source clang objects | `.struo/out/<target>/<sanitised_source>[-<arch>].o` |

## Resources

When `resource_bundle_name` is set, the library gets a resource bundle, which the application that
uses it embeds and signs. Directories are merged at the root of the bundle, unless they are in
`structured_resources`. Localized directories keep their structure. Struo compiles interface files and
Core Data models.

## Choose values by platform

The keys of a `select()` match these values of the target itself:

| Token group | Source | Example values |
| --- | --- | --- |
| Platform | `platform` | `ios`, `macos`, `tvos`, `watchos`, `visionos` |
| SDK variant | `sdk_variant` | `simulator`, `device` |
| Architecture | each entry of `archs` | `arm64`, `x86_64`, `arm64e`, `arm64_32` |
| Mac Catalyst | literal token when `mac_catalyst = True` | `mac_catalyst` |

Branch keys can combine tokens with `:` (e.g. `ios:simulator`); when
several branches match the longest matching key wins. A `default`
branch is selected when no other branch matches.

```starlark
sdk_frameworks = select({"ios": ["UIKit"], "macos": ["AppKit"]}),
```

See [Choose Values by Configuration](/guide/graph/apple#choose-values-by-configuration)
for the guided overview.

## How sources are compiled

The extension of a source file decides how it is compiled:

- **Swift** sources compile in one action, which writes the module, the Objective-C header, and the
  object files. A second action puts the objects into a library.
- **Objective-C, C, and C++** sources each compile in an action of their own, with the SDK that `xcrun`
  reports. Objective-C uses automatic reference counting.
- **Both together**: the objects of all languages end up in one library.
- **Several architectures**: everything is repeated for each one, and `lipo` combines the results.

A Swift action reserves as many CPU slots as the last `-j` in `swift_flags` says, and one without it.
Scanning for dependencies with `explicit_modules` reserves one.

Swift sources find the modules of dependencies through `-I` search paths. With `enable_modules = True`,
Struo writes a `module.modulemap` from `exported_headers`, and a header map, `<module_name>.hmap`, so that
both `#include "Foo.h"` and `#include <Module/Foo.h>` work in targets that use the library.

Struo compiles again when a source, a generated input, or a tool changes, including the path and version
of `swiftc`, `clang`, `libtool`, and `lipo`. It compares the modules of dependencies by content. A change
inside a dependency that leaves its module the same therefore doesn't compile this target again, and only
the linking is repeated.

On macOS, libraries contain no timestamps. That alone doesn't make every output the same byte for byte. To
compare two builds, use `struo build --verify-reproducible`.

When a dependency uses Swift Testing or XCTest, libraries that depend on it can import them too.

## Provider record

A target kind that you write can read these fields from `ctx["deps"]`:

| Field | Type | Meaning |
| --- | --- | --- |
| `label_id` | string | Name of the target in the graph |
| `swiftmodule_dir` | string | Directory holding the `.swiftmodule`, added to `-I` by consumers |
| `swift_testing` | bool | This library or a dependency requires Swift Testing |
| `xctest_support` | bool | This library or a dependency requires XCTest |
| `archive` | string | Final static archive path |
| `objc_header` | string | Generated `-Swift.h` header for Objective-C |
| `modulemap` | string | Path to the emitted `module.modulemap`, or empty |
| `hmap` | string | Path to the emitted `.hmap`, or empty |
| `exported_headers` | list&lt;string&gt; | Headers this target re-exposes to consumers |
| `exported_header_dirs` | list&lt;string&gt; | Parent directories of the exported headers, added to `-I` by consumers |
| `alwayslink` | bool | Whether to link all of the library |
| `transitive_swiftmodule_dirs` | list&lt;string&gt; | Module search paths of this library and its `exported_deps` |
| `transitive_swiftmodule_inputs` | list&lt;string&gt; | Module files of this library and its `exported_deps` |
| `transitive_exported_headers` | list&lt;string&gt; | Header paths from this and exported deps |
| `transitive_generated_headers` | list&lt;string&gt; | Generated Objective-C headers that users of the library need |
| `transitive_exported_header_dirs` | list&lt;string&gt; | Header search dirs from this and exported deps |
| `transitive_modulemaps` | list&lt;string&gt; | Module maps for users of the library |
| `transitive_hmaps` | list&lt;string&gt; | Header maps for users of the library |
| `transitive_framework_search_dirs` | list&lt;string&gt; | Framework search paths for users of the library |
| `transitive_framework_files` | list&lt;string&gt; | Files of those frameworks |
| `transitive_vfs_overlays` | list&lt;string&gt; | [Virtual file system overlay](https://clang.llvm.org/docs/LibTooling.html#virtual-files) files that map headers in generated frameworks to their sources |
| `transitive_archives` | list&lt;string&gt; | Archive paths for the link line |
| `transitive_alwayslink_archives` | list&lt;string&gt; | Those of them to link completely |
| `transitive_sdk_frameworks` | list&lt;string&gt; | SDK frameworks to link |
| `transitive_weak_sdk_frameworks` | list&lt;string&gt; | Weakly linked SDK frameworks |
| `transitive_sdk_dylibs` | list&lt;string&gt; | SDK dynamic libraries to link |
| `transitive_linkopts` | list&lt;string&gt; | Extra linker flags |
| `transitive_plugin_dylibs` | list&lt;string&gt; | Swift macros built as libraries |
| `transitive_plugin_executables` | list&lt;string&gt; | Swift macro programs and the modules that declare them |
| `transitive_defines` | list&lt;string&gt; | Preprocessor / conditional compilation flags |
| `transitive_link_framework_bundles` | list&lt;record&gt; | Dynamic frameworks to link |
| `transitive_framework_bundles` | list&lt;record&gt; | Dynamic frameworks that the application or test bundle embeds |
| `transitive_frameworks` | list&lt;string&gt; | Paths of the frameworks needed at run time |
| `transitive_resource_bundles` | list&lt;record&gt; | Resource bundles, with their files, for the application |

Dynamic frameworks are passed on through static libraries, so an application or test doesn't list a
framework that only one of its libraries uses.
