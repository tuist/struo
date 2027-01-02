# `apple_test_bundle`

An `apple_test_bundle` builds and runs tests written with XCTest or Swift Testing. Declare one for
each group of tests. For an existing Xcode project, Struo creates these targets through
[`xcode_workspace`](/reference/prelude/xcode_workspace).

## Example

```starlark
apple_test_bundle(
    name = "AppTests",
    srcs = ["AppTests/Sources/*.swift"],
    platform = "macos",
    swift_testing = True,
    labels = ["swift-testing"],
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_test_bundle apple-test-bundle-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `platform` | string | yes |  | Apple platform for the tests |
| `minimum_os` | string | no | `13.0` | Oldest version of the operating system to support |
| `explicit_modules` | bool | no | `false` | Find the Swift and Clang modules each file needs and cache them one by one. See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) |
| `dependency_check` | string | no | `off` | `error` fails when code imports a module that isn't in `deps`. Needs `explicit_modules` (not configurable) |
| `target_sdk_version` | string | no | `minimum_os` | SDK version to compile for |
| `sdk_variant` | string | no | `simulator` | `simulator` or `device`; ignored on macOS (not configurable) |
| `xcode_developer_dir` | string | no | active Xcode | Xcode developer directory used to resolve build tools |
| `product_name` | string | no | target name | Test bundle product name (not configurable) |
| `bundle_id` | string | no | `dev.struo.tests.<product_name>` | Test bundle identifier (not configurable) |
| `test_host` | target | no |  | Unsupported. Add the host `apple_application` to `deps` instead. |
| `resources` | list&lt;string&gt; | no | `[]` | Resource glob patterns bundled into the test bundle |
| `structured_resources` | list&lt;string&gt; | no | `[]` | Resource directory roots whose own basename is preserved inside the test bundle |
| `asset_catalogs` | list&lt;string&gt; | no | `[]` | Asset catalog paths compiled into the test bundle |
| `info_plist` | string | no |  | Info.plist template path |
| `info_plist_substitutions` | map&lt;string,string&gt; | no | `{}` | Build-setting values substituted into property-list placeholders |
| `entitlements` | string | no |  | Unsupported |
| `destination` | string | no |  | Unsupported. Choose a simulator with `device_type` and `os_version` instead. |
| `device_type` | string | no |  | Simulator device type to run on, as listed by `xcrun simctl list devicetypes`, such as `iPad Air 11-inch (M2)`; defaults per platform, see [Simulator](#simulator) |
| `os_version` | string | no |  | Simulator runtime version to run on, as listed by `xcrun simctl list runtimes`, such as `18.2`; defaults to the runtime matching the build SDK |
| `test_plan` | string | no |  | Unsupported. Use `test_env`, `test_arguments`, and `skipped_tests` |
| `test_env` | map&lt;string,string&gt; | no | `{}` | Environment variables passed to the test runner |
| `test_arguments` | list&lt;string&gt; | no | `[]` | Arguments passed to the test process |
| `skipped_tests` | list&lt;string&gt; | no | `[]` | Suite or case identifiers excluded from the test run |
| `sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link |
| `weak_sdk_frameworks` | list&lt;string&gt; | no | `[]` | SDK frameworks to link weakly |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | SDK dynamic libraries to link |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags |
| `clang_flags` | list&lt;string&gt; | no | `[]` | Extra Clang compiler flags for C, C++, Objective-C, and Objective-C++ test sources |
| `per_source_clang_flags` | map&lt;string,string&gt; | no | `{}` | Clang flags by test source path, each a list written as JSON |
| `per_source_language` | map&lt;string,string&gt; | no | `{}` | Clang language (`c`, `objective-c`, `c++`, or `objective-c++`) keyed by source path, overriding the language the file extension implies. Struo sets it for files whose type in an Xcode project differs from their extension |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions for both Swift and Clang |
| `swift_defines` | list&lt;string&gt; | no | `[]` | Swift compilation conditions |
| `clang_defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions |
| `exported_header_dirs` | list&lt;string&gt; | no | `[]` | Header search directories exported by the test target |
| `private_header_dirs` | list&lt;string&gt; | no | `[]` | Private header search directories used while compiling tests |
| `private_headers` | list&lt;string&gt; | no | `[]` | Private header files required while compiling tests |
| `bridging_header` | string | no |  | Objective-C bridging header imported into Swift test sources |
| `prefix_header` | string | no |  | Header included before every C, C++, and Objective-C test source |
| `binary_swift_plugins` | list&lt;string&gt; | no | `[]` | Prebuilt Swift macro programs, each as `<executable>#<module>` (not configurable) |
| `project_quote_headers` | list&lt;string&gt; | no | `[]` | Headers that sources can include by file name alone, as `#include "Name.h"`. Relative to the workspace root (not configurable) |
| `project_quote_headers_clang_only` | bool | no | `false` | Offer those headers to Clang and not to Swift (not configurable) |
| `prebuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run before compilation, in order. Source files among their outputs are compiled |
| `prepackage_actions` | list&lt;string&gt; | no | `[]` | Commands to run after linking and before resources are processed, in order |
| `postbuild_actions` | list&lt;string&gt; | no | `[]` | Commands to run after the bundle is assembled and before it is signed, in order |
| `swift_testing` | bool | no | `false` | Set it when the sources use Swift Testing (`import Testing`) |
| `ui_testing` | bool | no | `false` | Run as interface tests, which start the application in `deps` and control it |
| `labels` | list&lt;string&gt; | no | `[]` | Labels for choosing tests |
| `coverage_per_test` | bool | no | `false` | Measure which code the bundle reaches. See [coverage](#coverage) |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source files to measure, without the tests themselves |

Setting an unsupported attribute fails the build.

"Not configurable" means that the attribute doesn't accept `select()`. The three `_actions` attributes
hold entries in the
[build action format](/reference/prelude/apple_application#build-action-format). Struo sets
`_declared_deps`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_application`, `apple_swift_plugin`, `native_linkable`, `apple_generated_files` | Code under test, optional host application, native linkables, compiler plugins, and generated package files |
| `build_order` | `apple_test_bundle` | Test bundles to build first, without linking or embedding them or running their tests |
| `build_tools` | `apple_executable` | Host executables built before the test bundle without being linked into it |
| `test_tools` | `apple_application`, `apple_executable` | Command-line executables staged beside the test bundle without linking or selecting a test host |
| `modulemap_products` | `apple_linkable` | Frameworks of an Xcode project whose module maps the compiler reads, without linking them |
| `artifact_tools` | `artifact` | Downloaded tools that a build action uses |

## Providers

The target emits `apple_test_bundle`, `apple_bundle`, and `struo_test_info`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `default`, `bundle`, `dsyms` |  |
| `test` | `default`, `test_results`, `coverage` |  |
| `test-discovery` | `test_inventory` |  |

Building and testing need macOS with Xcode. Tests run on the Mac itself or in a
simulator, so `struo test` fails with `sdk_variant = "device"`. Tests with
`ui_testing = True` need a simulator platform and one application in `deps`; they
do not run as macOS tests.

## Outputs

| Output | Location |
| --- | --- |
| Test bundle | `.struo/out/<target>/<product_name>.xctest` |
| C, C++, and Objective-C objects | `.struo/out/<target>/Objects/*.o` for mixed-language test targets |
| macOS test binary | `.struo/out/<target>/<product_name>.xctest/Contents/MacOS/<product_name>` |
| Other Apple platform test binary | `.struo/out/<target>/<product_name>.xctest/<product_name>` |
| iOS interface-test runner | `.struo/out/<target>/<product_name>-Runner.app` |
| iOS interface-test bundle | `.struo/out/<target>/<product_name>-Runner.app/PlugIns/<product_name>.xctest` |
| macOS property list | `.struo/out/<target>/<product_name>.xctest/Contents/Info.plist` |
| Other Apple platform property list | `.struo/out/<target>/<product_name>.xctest/Info.plist` |
| macOS resources | `.struo/out/<target>/<product_name>.xctest/Contents/Resources` |
| Other Apple platform resources | `.struo/out/<target>/<product_name>.xctest` |
| Compiled asset catalog | `Assets.car` in the platform-specific resource location |
| Runtime frameworks | The test bundle's `Frameworks` directory when dependencies require them |
| macOS code signature | `.struo/out/<target>/<product_name>.xctest/Contents/_CodeSignature/CodeResources` |
| Other Apple platform code signature | `.struo/out/<target>/<product_name>.xctest/_CodeSignature/CodeResources` |
| Test results | `.struo/out/<target>/test/test_results.json` after `struo test` |
| Test log | `.struo/out/<target>/test/swift-testing.log` for Swift Testing or `xctest.log` for XCTest |
| Native runner output | `.struo/out/<target>/test/native_results.txt` |

## Simulator

Tests run in a simulator that Struo creates the first time and uses again later. It is named after its
device and version, such as `Struo iPhone 15 (iOS 26.5)`. Without `device_type`, the device is an
iPhone 15, an Apple Watch Series 9 (45mm), an Apple TV 4K (3rd generation), or an Apple Vision Pro.
Without `os_version`, Struo takes the installed version that matches the SDK, and otherwise the newest
one. When the version you ask for isn't installed, the run fails. Set `STRUO_APPLE_SIMULATOR_UDID` to use
a specific simulator.

```starlark
platform = "ios",
device_type = "iPad Air 11-inch (M2)",
os_version = "18.2",
```

## How tests run

On macOS, XCTest bundles run through Xcode's `test-without-building`, with or without an application, and
Xcode applies `skipped_tests` and the tests you select. Struo caches compiling and linking, and runs the
tests every time. A bundle with only Swift Testing tests runs without Xcode's test runner.

When `deps` has one application that isn't an extension, the tests run inside it. They use the
application's own code, which isn't copied into the test bundle.

For interface tests, Struo builds and signs the platform's runner app with the test bundle in `PlugIns`,
and starts the application under test. It embeds `XCUnit.framework` when the selected Xcode has it. Xcode
27.2 doesn't.

A bundle that depends on a Swift macro can import the macro's module, so code inside
`#if canImport(<macro module>)` compiles. Macros run on the Mac, so such a bundle and everything it
depends on is built for the Mac too.

## What the bundle contains

List only the frameworks the tests use directly. Struo puts all the frameworks they need at run time into
the bundle and then signs it.

Resources are at the root of the bundle on iOS and in `Contents/Resources` on macOS. Directories in
`structured_resources` keep their name. An `info_plist` can use build settings as placeholders, and for an
Xcode project also the path of the sources.

Struo adds the search paths for XCTest and for its Swift helpers, such as `XCTFail`.

## Reported Results

A bundle with only Swift Testing tests reports each test as passed, failed, skipped, or not run. An issue
that a test marks as known isn't a failure.

When a script of an Xcode project generates Swift sources for such a bundle, it runs in Xcode's test runner
instead, because the script may add XCTest tests after Struo has loaded the project.

A bundle with XCTest tests runs in Xcode's test runner, and so does every bundle that runs in a simulator.
Struo takes the outcome and duration of each test from there, including Swift Testing tests in the same
bundle. Linking Swift Testing for a dependency doesn't change how a bundle runs.

Struo also lists the tests it finds in the sources, so that it can split them into batches. A test that
the runner didn't report stays "unknown" and isn't counted as passed. When the runner reports a complete
total that matches the tests it listed, Struo uses that and drops the others, such as tests in code that
wasn't compiled. Declarations with the same name give one result, which fails when any of them fails.

## Coverage

With `coverage_per_test = True`, Struo records which code the bundle reaches, so that
[test selection](/guide/graph/test-selection#coverage-assisted-selection) can leave it out when a
change doesn't affect it. It measures the bundle as one unit, named `<target>::invocation`, and not
each test in it. Only that whole unit can be requested.

List the files to measure in `coverage_sources`, and compile the targets they are in with
`-profile-generate -profile-coverage-mapping` for Swift or
`-fprofile-instr-generate -fcoverage-mapping` for Clang. Struo adds these to the bundle itself. This
needs Python 3 and Xcode.

Coverage is incomplete when a test is skipped or fails, when a file in `coverage_sources` wasn't
compiled with these flags, when the tests start another process, and when they run on a device or as
interface tests. Struo then keeps selecting the bundle by its dependencies.
