# `apple_framework`

An `apple_framework` builds a dynamic framework from Swift, Objective-C, C, or C++ sources. Declare
one for code that several applications or extensions load at run time. For code linked into one
application, use [`apple_library`](/reference/prelude/apple_library).

## Example

```starlark
apple_framework(
    name = "UI",
    srcs = ["UI/Sources/*.swift"],
    platform = "ios",
    minimum_os = "17.0",
    sdk_variant = "simulator",
    bundle_id = "dev.struo.UI",
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_framework apple-framework-minimal
```

Building needs macOS with Xcode, or Linux with Swift and xtool, as described in
[Build iOS Applications on Linux](/guide/graph/apple/linux).

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform for the framework |
| `minimum_os` | string | no | `13.0` | Oldest version of the operating system to support |
| `explicit_modules` | bool | no | `false` | Find the Swift and Clang modules each file needs and cache them one by one. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) |
| `dependency_check` | string | no | `off` | `error` fails when code imports a module that isn't in `deps`. Needs `explicit_modules` (not configurable) |
| `target_sdk_version` | string | no | `minimum_os` | SDK version to compile for |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`; ignored on macOS (not configurable) |
| `xcode_developer_dir` | string | no | active Xcode on macOS; registered `darwin` SDK on Linux | Xcode Developer directory on macOS or xtool Darwin SDK Developer directory on Linux |
| `bundle_id` | string | no | `dev.struo.<product_name>` | Framework bundle identifier |
| `product_name` | string | no | target name | Framework product name (not configurable) |
| `module_name` | string | no | `product_name` | Swift module name |
| `swift_objc_header_name` | string | no | `<module_name>-Swift.h` | Public Objective-C interface header filename for a Swift-only framework. Set an empty string to omit it. For an Xcode project, Struo takes it from `SWIFT_INSTALL_OBJC_HEADER` and `SWIFT_OBJC_INTERFACE_HEADER_NAME` |
| `headers` | list&lt;string&gt; | no | `[]` | Headers packaged with the framework |
| `exported_headers` | list&lt;string&gt; | no | `[]` | Headers exported to downstream consumers |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories exported to downstream consumers |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories used only while compiling the framework |
| `private_headers` | list&lt;string&gt; | no | `[]` | Private header files required while compiling the framework |
| `resources` | list&lt;string&gt; | no | `[]` | Resource glob patterns bundled into the framework |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Resource directory roots whose own basename is preserved in the framework |
| `asset_catalogs` | list&lt;string&gt; | no | `[]` | Asset catalog paths compiled into the framework bundle |
| `privacy_manifest` | string | no |  | Privacy manifest placed in the framework bundle |
| `metal_flags` | list&lt;string&gt; | no | `[]` | Metal compiler flags applied to every `.metal` source |
| `metal_library_name` | string | no | `"default"` | Name of the Metal library, without its extension |
| `metal_header_dirs` | list&lt;string&gt; | no | `[]` | Directories the `.metal` sources include headers from; their headers become compile inputs |
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link weakly |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | SDK dynamic libraries to link |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang compiler flags |
| `per_source_clang_flags` | map&lt;string,string&gt; | no | `{}` | Clang flags by source path, each a list written as JSON (not configurable) |
| `per_source_language` | map&lt;string,string&gt; | no | `{}` | Clang language (`c`, `objective-c`, `c++`, or `objective-c++`) keyed by source path, overriding the language the file extension implies. Struo sets it for files whose type in an Xcode project differs from their extension (not configurable) |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions for both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions |
| `enable_testing` | bool | no | `false` | Makes internal Swift declarations available to dependent tests |
| `binary_swift_plugins` | list&lt;string&gt; | no | `[]` | Prebuilt Swift macro programs, each as `<executable>#<module>` (not configurable) |
| `project_quote_headers` | list&lt;string&gt; | no | `[]` | Headers that sources can include by file name alone, as `#include "Name.h"`. Relative to the workspace root (not configurable) |
| `project_quote_headers_clang_only` | bool | no | `false` | Offer those headers to Clang and not to Swift (not configurable) |
| `swift_testing` | bool | no | `false` | Compiles sources that import the Swift Testing framework |
| `xctest_support` | bool | no | `false` | Compiles sources that import the XCTest framework |
| `library_evolution` | bool | no | `false` | Emits stable Swift module interfaces for binary compatibility |
| `emit_dsym` | bool | no | `false` | Emits debug information for symbol bundles |
| `archs` | list&lt;string&gt; | no | host architecture | Target architectures (not configurable) |
| `mac_catalyst` | bool | no | `false` | Builds the Mac Catalyst variant (not configurable) |
| `alwayslink` | bool | no | `false` | Load all of the framework's own compiled code when linking it |
| `exported_deps` | list&lt;string&gt; | no | `[]` | Dependency target identifiers whose module interfaces flow to consumers. For a Swift-only framework, list the dependencies used by its public Objective-C interface. |
| `bridging_header` | string | no |  | Objective-C bridging header used by Swift sources |
| `prefix_header` | string | no |  | Header included before every C, C++, and Objective-C source |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled (not configurable) |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after linking and before resources are processed, in order (not configurable) |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the framework is assembled and before it is signed, in order (not configurable) |
| `enable_modules` | bool | no | `false` | Emits and consumes a Clang module map for exported headers |
| `modulemap` | string | no |  | Authored Clang module map retained in the framework |
| `modulemap_headers` | list&lt;string&gt; | no | `[]` | Headers named by the authored module map, including private explicit submodules |
| `auxiliary_modulemaps` | list&lt;string&gt; | no | `[]` | Additional Clang module maps referenced by the framework's public Swift interface |

"Not configurable" means that the attribute doesn't accept `select()`. The three `_actions` attributes
hold entries in the
[build action format](/reference/prelude/apple_application#build-action-format). Struo sets
`_declared_deps` and `_local_linkopts`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_resource`, `apple_swift_plugin`, `native_linkable` | Libraries, resources, native linkables, and Swift compiler plugins linked or embedded by the framework |
| `build_tools` | `apple_executable` | Host executables built before the framework without being linked into it |
| `modulemap_products` | `apple_linkable` | Frameworks of an Xcode project whose module maps the compiler reads, without linking them |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

## Providers

The target emits `apple_linkable`, `apple_framework`, and
`apple_bundle`. [Provider fields](#provider-fields) lists what they hold.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `framework`, `dsyms`, `swiftmodule` |

## Outputs

| Output | Location |
| --- | --- |
| Framework bundle | `.struo/out/<target>/<product_name>.framework` |
| Dynamic library | `.struo/out/<target>/<product_name>.framework/<product_name>` |
| Swift module | `.struo/out/<target>/<product_name>.framework/Modules/<module_name>.swiftmodule/<target-triple>.swiftmodule` |
| Swift documentation | `.struo/out/<target>/<product_name>.framework/Modules/<module_name>.swiftmodule/<target-triple>.swiftdoc` |
| Module map | `.struo/out/<target>/<product_name>.framework/Modules/module.modulemap` |
| Property list | `.struo/out/<target>/<product_name>.framework/Info.plist` |
| Code signature | `.struo/out/<target>/<product_name>.framework/_CodeSignature/CodeResources` |

## Linking and embedding

An application or test lists only the frameworks it uses directly. Struo embeds the frameworks those
depend on too, each one once.

The linker takes only the parts it needs from static libraries in `deps`, unless a library sets
`alwayslink`. The framework's own code is always linked completely.

Those static libraries become part of the framework, and targets that use the framework don't link them
again on its account.

Each framework, application, and test bundle links the static libraries it depends on. When two
frameworks use the same static library, both contain it, because one framework doesn't necessarily make
the library's Swift symbols available to others.

An imported static framework is linked once, like a static library, and isn't embedded.

## Compiling

`.metal` files in `srcs` compile with the Metal toolchain of the installed Xcode
and link into `default.metallib` in the framework bundle.

On macOS, Struo selects the SDK through `SDKROOT` and the compiler arguments, so the framework records
the SDK version it was built with, whatever `minimum_os` is. It also links in the linker's reproducible
mode. To check that two builds give the same bytes, use `struo build --verify-reproducible`.

Swift modules have the layout Xcode uses, with one file for each architecture and platform. Other targets
find them through the framework search path.

C and Objective-C code that uses the framework needs only its headers and module map, so it can compile
before the framework is linked.

When a dependency uses XCTest or Swift Testing, the framework and the targets that use it can import them
too. On macOS, Struo then adds the platform's Developer search paths.

## Provider fields

| Field | Type | Meaning |
| --- | --- | --- |
| `framework_path` | string | Built framework directory |
| `framework_module_name` | string | Module name used by direct consumers |
| `framework_files` | list&lt;string&gt; | Files of the framework |
| `swift_testing` | bool | This framework or a dependency requires Swift Testing |
| `xctest_support` | bool | This framework or a dependency requires XCTest |
| `transitive_swiftmodule_dirs` | list&lt;string&gt; | Dependency Swift module search directories required by consumers; the framework's own module is found through its framework search path |
| `transitive_swiftmodule_inputs` | list&lt;string&gt; | Swift module files for targets that use this framework |
| `transitive_exported_header_dirs` | list&lt;string&gt; | Dependency header search directories required to import this framework's module |
| `transitive_modulemaps` | list&lt;string&gt; | Dependency Clang module maps required to import this framework's module |
| `transitive_hmaps` | list&lt;string&gt; | Dependency header maps required to import this framework's module |
| `transitive_framework_search_dirs` | list&lt;string&gt; | Additional framework search directories required by consumers |
| `transitive_framework_files` | list&lt;string&gt; | Framework metadata inputs required by consumer compile actions |
| `transitive_vfs_overlays` | list&lt;string&gt; | Virtual file-system overlays required by consumer compile actions |
| `transitive_archives` | list&lt;string&gt; | Empty, because the framework already contains them |
| `absorbed_static_archives` | list&lt;string&gt; | Static archives already linked into this framework |
| `transitive_plugin_dylibs` | list&lt;string&gt; | Host-loaded Swift compiler plugins required by downstream source |
| `transitive_plugin_executables` | list&lt;string&gt; | Swift macro programs and the modules that declare them, for targets that use this framework |
| `transitive_link_framework_bundles` | list&lt;record&gt; | Framework bundles a downstream link action must link directly |
| `transitive_framework_bundles` | list&lt;record&gt; | Every framework needed at run time, each once, with its path, module name, files, and target |
| `transitive_frameworks` | list&lt;string&gt; | Paths of the frameworks needed at run time |

The record of a framework that Struo built can include `binary`, the path of its dynamic library.
Imported frameworks don't have it.
