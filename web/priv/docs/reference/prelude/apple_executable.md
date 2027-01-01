# `apple_executable`

An `apple_executable` builds a command-line program for an Apple platform, without an application
bundle. Declare one for a tool written in Swift or C. Struo creates it for the tool targets of an
[Xcode project](/guide/graph/apple/xcode).

## Example

```starlark
apple_executable(
    name = "hello",
    srcs = ["Sources/**/*.swift"],
    platform = "macos",
    minimum_os = "14.0",
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_executable apple-executable-minimal
```

Building needs macOS with Xcode, or Linux with Swift and xtool, as described in
[Build iOS Applications on Linux](/guide/graph/apple/linux). `struo run` needs macOS.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform, such as `macos` |
| `minimum_os` | string | no | `13.0` | Oldest version of the operating system to support |
| `target_sdk_version` | string | no | `minimum_os` | SDK version to compile for |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`. Ignored on macOS |
| `xcode_developer_dir` | string | no | active Xcode on macOS; registered `darwin` SDK on Linux | Developer directory of Xcode, or of xtool's SDK on Linux |
| `product_name` | string | no | target name | Name of the program |
| `module_name` | string | no | `product_name` | Name of the Swift module |
| `swift_parse_as_library` | bool | no | whether `srcs` lacks a `main.swift` | Set it to choose how Swift finds the entry point: `false` for top-level code, `true` for `@main` |
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link weakly |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | SDK dynamic libraries to link |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang flags for C sources |
| `per_source_clang_flags` | map&lt;string,string&gt; | no | `{}` | Clang flags by source path, each a list written as JSON |
| `per_source_language` | map&lt;string,string&gt; | no | `{}` | Language by source path. Only `c` works here |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions for both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions |
| `bridging_header` | string | no |  | Objective-C header that Swift sources can use |
| `prefix_header` | string | no |  | Header included before every C source |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header directories that other targets can search |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Header directories to search while compiling this target |
| `private_headers` | list&lt;string&gt; | no | `[]` | Headers that compiling this target needs |
| `project_quote_headers` | list&lt;string&gt; | no | `[]` | Headers that sources can include by file name alone, as `#include "Name.h"`. Relative to the workspace root |
| `project_quote_headers_clang_only` | bool | no | `false` | Offer those headers to Clang and not to Swift |
| `explicit_modules` | bool | no | `false` | Find the modules each file needs and cache them one by one. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) |
| `dependency_check` | string | no | `off` | `error` fails when code imports a module that isn't in `deps`. Needs `explicit_modules` |
| `binary_swift_plugins` | list&lt;string&gt; | no | `[]` | Prebuilt Swift macro programs, each as `<executable>#<module>` |
| `enable_testing` | bool | no | `false` | Let tests use `@testable import` |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled into the executable |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after linking, before frameworks and resource bundles are placed beside the executable |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after frameworks and resource bundles are in place, before signing |

The three `_actions` attributes hold entries in the
[build action format](/reference/prelude/apple_application#build-action-format). They don't accept
`select()`, and neither do `platform`, `sdk_variant`, `product_name`, `module_name`,
`swift_parse_as_library`, `dependency_check`, `binary_swift_plugins`, and the two
`project_quote_headers` attributes.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_framework`, `apple_swift_plugin`, `native_linkable` | Libraries, frameworks, and Swift macros. Put Objective-C and C++ code for a Swift tool in an [`apple_library`](/reference/prelude/apple_library) |
| `build_tools` | `apple_executable` | Programs to build first, without linking them |
| `modulemap_products` | `apple_linkable` | Frameworks of an Xcode project whose module maps the compiler reads, without linking them |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

## Providers and verbs

The target emits `apple_executable`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
| `run` | `default` |

The program is signed ad hoc. Frameworks and resource bundles it needs at run time are placed beside
it.

## Tools of an Xcode project

In an Xcode project, a target of type `com.apple.product-type.tool.host-build` is a tool that runs while
other targets are built. Struo makes it an `apple_executable` for macOS, which only a Mac can build and
run, and lists it in the `build_tools` of the targets that need it. When it declares
`SWIFT_IMPLEMENTS_MACROS_FOR_MODULE_NAMES`, Struo passes it to the Swift compiler of those targets as a
macro.
