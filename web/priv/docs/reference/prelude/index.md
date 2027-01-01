# Target Kinds

Struo ships target kinds for supported languages and platforms. Each target
kind defines its accepted attributes and dependencies, the providers it emits,
and the verbs it exposes. Its reference page also lists known
limitations and a copyable declaration when one is available.

Use [`struo query schema`](/reference/cli/query/schema) to inspect the same
contract from the command line. [Find your project type](/guide/graph/ecosystems)
or [print a starter](/examples#find-an-example-for-your-project) before writing a declaration.

Each schema reports whether an attribute is required, configurable, and
implemented, plus any fixed set of allowed values. An attribute marked as not
implemented remains discoverable for compatibility, but validation rejects it
with a focused repair before analysis. Tool requirements list the executable
alternatives Struo can use, so an agent can discover missing setup without
reading prose documentation.

Run `struo query schema <KIND>` to find an example slug. Then run
[`struo query example <KIND> <SLUG>`](/reference/cli/query/example) to print
the example files. Repository contributors can run
`mise run examples:verify-portable` to run the portable ones. Platform-specific
examples are covered by their dedicated toolchain setup and action tests.

## Dependency resolution stages

[`lock_proposal`](/reference/prelude/lock_proposal) holds the pins `struo lock` writes.
The other target kinds cover dependency resolution entry points and intermediate
stages you may see when inspecting a resolved graph. Use the workspace or
dependency page for your ecosystem to choose which target to declare.

- Bazel: [module metadata](/reference/prelude/bazel_module_metadata),
  [module resolution](/reference/prelude/bazel_module_resolution),
  [repository content](/reference/prelude/bazel_repository_content), and
  [resolved graph](/reference/prelude/bazel_resolved_graph).
- Cargo: [compile unit](/reference/prelude/cargo_compile_unit),
  [graph definitions](/reference/prelude/cargo_graph_definitions),
  [lock output](/reference/prelude/cargo_lock_output),
  [lockfile](/reference/prelude/cargo_lockfile),
  [registry metadata](/reference/prelude/cargo_registry_metadata),
  [source](/reference/prelude/cargo_source), and
  [source set](/reference/prelude/cargo_source_set).
- Published programs: [GitHub release metadata](/reference/prelude/github_release_metadata)
  and [release file](/reference/prelude/release_file).
- Gradle: [declarations](/reference/prelude/gradle_declarations).
- Mix: [Hex metadata](/reference/prelude/mix_hex_metadata),
  [Hex source](/reference/prelude/mix_hex_source),
  [repository metadata](/reference/prelude/mix_repository_metadata),
  [resolved dependencies](/reference/prelude/mix_resolved_dependencies), and
  [source metadata](/reference/prelude/mix_source_metadata).
- SwiftPM: [package catalog](/reference/prelude/swift_package_catalog),
  [lock update](/reference/prelude/swift_package_lock_update), and
  [package metadata](/reference/prelude/swift_package_metadata).
- Xcode: [package catalog](/reference/prelude/xcode_package_catalog).

## Artifact target kinds

- [`artifact`](/reference/prelude/artifact): package explicitly selected files
  with optional versioned consumption contracts for publication.

## Container target kinds

Start with [Container Images](/guide/graph/containers) to choose between an
existing Dockerfile and typed image composition.

- [`dockerfile_image`](/reference/prelude/dockerfile_image): build an existing
  Dockerfile with instruction snapshots or BuildKit.
- [`oci_layer`](/reference/prelude/oci_layer): deterministic filesystem layer.
- [`oci_image`](/reference/prelude/oci_image): image assembled from ordered layers.
- [`oci_index`](/reference/prelude/oci_index): multi-platform image index.
- [`oci_pull`](/reference/prelude/oci_pull): digest-pinned registry input.
- [`oci_import`](/reference/prelude/oci_import): tracked image archive input.
- [`oci_load`](/reference/prelude/oci_load): load built archives into a local engine.
- [`oci_push`](/reference/prelude/oci_push): publish a built image or index.

## Shell test target kinds

[`shellspec_test`](/reference/prelude/shellspec_test) runs shell-based tests
through the generic test verb with normalized results.

## Apple target kinds

- [`apple_library`](/reference/prelude/apple_library): Swift,
  Objective-C, C, and C++ static library
- [`apple_system_module`](/reference/prelude/apple_system_module): authored
  Clang system module map and system-library linkage
- [`swift_macro`](/reference/prelude/swift_macro): Swift
  compiler-plugin dynamic library loaded by `apple_library` dependencies
- [`apple_framework`](/reference/prelude/apple_framework): dynamic
  Apple framework bundle
- [`apple_executable`](/reference/prelude/apple_executable): Apple command-line
  tool without an application bundle.
- [`apple_application`](/reference/prelude/apple_application): Apple
  application bundle
- [`apple_resource_bundle`](/reference/prelude/apple_resource_bundle):
  resources packaged independently and propagated to an application
- [`apple_thinned_package`](/reference/prelude/apple_thinned_package):
  device-specific archive for application size analysis
- [`apple_test_bundle`](/reference/prelude/apple_test_bundle): XCTest
  bundle assembled for an external runner
- [`apple_xcframework_import`](/reference/prelude/apple_xcframework_import):
  one platform and architecture slice of a prebuilt XCFramework
- [`apple_artifact_bundle_import`](/reference/prelude/apple_artifact_bundle_import):
  one triple's variant of a prebuilt static library artifact bundle

## Core target kinds

- Group files with [`filegroup`](/reference/prelude/filegroup), tests with [`test_suite`](/reference/prelude/test_suite), or give a target another name with [`alias`](/reference/prelude/alias).
- Generate files with [`genrule`](/reference/prelude/genrule) or unpack an archive with [`archive_extract`](/reference/prelude/archive_extract).
- [`script`](/reference/prelude/script): a name for a script with `# struo` lines.
- [`script_environment`](/reference/prelude/script_environment): command-line tools on a script's private search path.
- [`script_file`](/reference/prelude/script_file): the target behind a script's path.
- [`archive_download`](/reference/prelude/archive_download): checksum-pinned
  compressed archive materialized as a cacheable directory
- [`github_release`](/reference/prelude/github_release): program from the files of
  a GitHub release, pinned for each platform
- [`loop`](/reference/prelude/loop): agent loop whose steps change code, check
  it, and act on the result once checks and approvals pass

## System dependencies

Use [`system_dependency`](/reference/prelude/system_dependency) to declare a tool or library. Sources include [HTTP releases](/reference/prelude/http_release), [Nix closures](/reference/prelude/nix_closure) and [Nix store derivations](/reference/prelude/nix_store_derivation).

## Bazel target kinds

Start with a [workspace](/reference/prelude/bazel_workspace). Inspect a [target](/reference/prelude/bazel_target), [binary](/reference/prelude/bazel_binary) or [test](/reference/prelude/bazel_test).

## Xcode target kinds

- [`xcode_workspace`](/reference/prelude/xcode_workspace): existing Xcode
  project or workspace lowered into Apple application, framework, library,
  resource bundle, and test targets

See [Xcode Projects](/guide/graph/apple/xcode) for pointing Struo at a project
you already have.

## Android target kinds

- [`android_resource`](/reference/prelude/android_resource): Android
  resources and assets compiled into a static resource package
- [`android_library`](/reference/prelude/android_library): Android
  Java library packaged as a Java archive and Android library archive
- [`android_local_test`](/reference/prelude/android_local_test): Android
  Java and Kotlin local tests run on the host Java virtual machine
- [`android_instrumentation_test`](/reference/prelude/android_instrumentation_test):
  Android instrumentation tests run on a device or emulator
- [`android_binary`](/reference/prelude/android_binary): Android application package
  built from Java sources, resources, native libraries, Android resource
  dependencies, and Android library dependencies

## Swift target kinds

For build tools, see [Swift package plugins](/reference/prelude/swift_package_plugin) and [build tools](/reference/prelude/swift_package_build_tools).

- [`swift_package_workspace`](/reference/prelude/swift_package_workspace):
  native Swift Package Manager workspace lowered into first-party Apple targets
- [`swift_package_dependencies`](/reference/prelude/swift_package_dependencies):
  read-only inspection of bound legacy Swift package graph snapshots
- [`swift_package_pin`](/reference/prelude/swift_package_pin): one synthetic
  inspection-only locked Swift package identity and its transitive edges
- [`swift_android_library`](/reference/prelude/swift_android_library):
  Swift shared library compiled for Android and packaged through Android
  native-library providers

## Kotlin target kinds

For Gradle resolution, see [dependencies](/reference/prelude/gradle_dependencies), [Maven artifacts](/reference/prelude/maven_artifact), [metadata responses](/reference/prelude/gradle_metadata_response), [classpaths](/reference/prelude/gradle_classpath) and [lock updates](/reference/prelude/gradle_lock_update).

- [`gradle_workspace`](/reference/prelude/gradle_workspace): native main Java
  compilation discovery with graph-owned Maven resolution
- [`gradle_java_compile`](/reference/prelude/gradle_java_compile): direct Java
  compilation into a deterministic classes-only archive
- [`kotlin_jvm_library`](/reference/prelude/kotlin_jvm_library): Kotlin
  library compiled into a Java archive with typed classpath roles
- [`kotlin_jvm_binary`](/reference/prelude/kotlin_jvm_binary): runnable Kotlin
  main class for the host Java virtual machine
- [`kotlin_jvm_test`](/reference/prelude/kotlin_jvm_test): host-side Kotlin
  tests with normalized Struo test results
- [`java_import`](/reference/prelude/java_import): prebuilt Java archives,
  such as Maven artifacts, exposed as a Java library provider
- [`kotlin_apple_framework`](/reference/prelude/kotlin_apple_framework):
  Kotlin/Native framework bundle consumed by Apple application and test
  targets

## Elixir target kinds

- [`mix_workspace`](/reference/prelude/mix_workspace): native integration seed
  that derives development, test, production, lint, test, and release targets
  from `mix.exs`
- [`mix_dependencies`](/reference/prelude/mix_dependencies): locked Mix and Hex
  dependency graph imported as independently scheduled packages
- [`mix_package`](/reference/prelude/mix_package): one generated package with
  locked identity and native Mix or Rebar compilation
- [`mix_project`](/reference/prelude/mix_project): first-party Mix project
  compiled against separately cached application dependencies
- [`mix_release`](/reference/prelude/mix_release): cacheable Mix release
  assembled from a compiled first-party project
- [`elixir_library`](/reference/prelude/elixir_library): Elixir
  code compiled into cacheable bytecode with a target-level compiler
  action
- [`elixir_test`](/reference/prelude/elixir_test): ExUnit tests run against
  an already compiled Elixir application

## GitHub Actions target kinds

Follow a [job instance](/reference/prelude/github_job_instance) to its [steps](/reference/prelude/github_step), [actions](/reference/prelude/github_action) and [action revisions](/reference/prelude/github_action_revision).

- [`github_workflows`](/reference/prelude/github_workflows): native
  integration seed that finds the workflows in `.github/workflows` and runs
  the ones an event starts
- [`github_workflow`](/reference/prelude/github_workflow): one workflow file,
  which depends on its jobs
- [`github_job`](/reference/prelude/github_job): one job, which depends on the
  jobs in its `needs`

## Python target kinds

- [`pytest_test`](/reference/prelude/pytest_test): pytest suites with exact
  case execution and automatic file or case batching

## Ruby target kinds

- [`rspec_test`](/reference/prelude/rspec_test): Ruby Specification suites
  with exact example execution and automatic batching
- [`minitest_test`](/reference/prelude/minitest_test): Minitest files exposed
  as independently scheduled units

## Nx and Turborepo target kinds

- Nx: [workspace](/reference/prelude/nx_workspace), [task](/reference/prelude/nx_task), [test](/reference/prelude/nx_test).
- Turborepo: [workspace](/reference/prelude/turbo_workspace), [task](/reference/prelude/turbo_task), [test](/reference/prelude/turbo_test).

## JavaScript target kinds

- Packages: [package](/reference/prelude/javascript_package), [package build](/reference/prelude/javascript_package_build), [Yarn Berry package](/reference/prelude/javascript_berry_package).
- Resolution: [lockfile](/reference/prelude/javascript_lockfile), [node_modules](/reference/prelude/javascript_node_modules), [registry metadata](/reference/prelude/javascript_registry_metadata), [runtime metadata](/reference/prelude/javascript_runtime_metadata).

- [`javascript_dependencies`](/reference/prelude/javascript_dependencies):
  frozen package-manager installations for JavaScript builds
- [`javascript_build`](/reference/prelude/javascript_build): package scripts
  with locked workspace dependencies and declared build products
- [`pnpm_workspace`](/reference/prelude/pnpm_workspace): discovery for plain
  pnpm workspaces, with [`pnpm_build`](/reference/prelude/pnpm_build) and
  [`pnpm_test`](/reference/prelude/pnpm_test) script targets
- [`vitest_test`](/reference/prelude/vitest_test): Vitest suites with exact
  case execution and automatic batching
- [`jest_test`](/reference/prelude/jest_test): Jest suites with exact case
  execution and automatic batching
- [`node_test`](/reference/prelude/node_test): one built-in Node.js test file
  per independently selectable target

## React Native target kinds

- [`react_native_workspace`](/reference/prelude/react_native_workspace): an existing React Native project.
- [`react_native_dependencies`](/reference/prelude/react_native_dependencies):
  locked JavaScript dependency graph and native-module identities
- [`react_native_module`](/reference/prelude/react_native_module): one
  resolver-generated native module
- [`react_native_autolinking`](/reference/prelude/react_native_autolinking):
  normalized native-module discovery
- [`react_native_codegen`](/reference/prelude/react_native_codegen): New
  Architecture native interface generation
- [`react_native_bundle`](/reference/prelude/react_native_bundle): Metro
  bundle, Hermes bytecode, assets, and source map
- [`react_native_apple_application`](/reference/prelude/react_native_apple_application):
  CocoaPods and Xcode application build and simulator launch
- [`react_native_android_application`](/reference/prelude/react_native_android_application):
  Gradle application build and emulator launch
- [`react_native_metro`](/reference/prelude/react_native_metro): live
  development server with Fast Refresh

## Rust target kinds

- [`cargo_workspace`](/reference/prelude/cargo_workspace): native integration seed
  that derives first-party and locked external targets from `Cargo.toml`
- [`cargo_dependencies`](/reference/prelude/cargo_dependencies): the crates
  of a Cargo workspace, for Rust targets you declare yourself, resolved into one
  [dependency set](/reference/prelude/cargo_dependency_set)
- [`rust_library`](/reference/prelude/rust_library): Rust library artifact consumed
  by downstream Rust targets, or native static or shared libraries consumed
  by Apple and Android targets
- [`rust_mobile_library`](/reference/prelude/rust_mobile_library): Rust
  native library materialized by Apple and Android consumers under one
  target label
- [`rust_binary`](/reference/prelude/rust_binary): Rust executable built
  from a main crate and Rust deps, with build and run verbs
- [`rust_test`](/reference/prelude/rust_test): Rust test crate compiled
  with `rustc --test` and run through Struo's test verb
- [`rust_crate`](/reference/prelude/rust_crate): resolved third-party
  Cargo package lowered into a Rust library target
- [`rust_proc_macro`](/reference/prelude/rust_proc_macro): Rust
  procedural macro compiled for Rust targets
- [`rust_build_script`](/reference/prelude/rust_build_script): Cargo
  build script compiled from its build-dependencies alone

## Go target kinds

- [`go_workspace`](/reference/prelude/go_workspace): native integration seed
  that derives packages, commands, tests, and modules from `go.mod`
- [`go_dependencies`](/reference/prelude/go_dependencies): locked, vendored Go
  module graph imported as queryable targets
- [`go_module`](/reference/prelude/go_module): one generated checksum-bound Go
  module and its complete vendored source tree
- [`go_module_resolution`](/reference/prelude/go_module_resolution): graph-owned
  native requirement resolution and guarded update proposals
- [`go_module_metadata`](/reference/prelude/go_module_metadata): generated
  authenticated metadata for one exact version or local replacement
- [`go_resolved_graph`](/reference/prelude/go_resolved_graph): generated settled
  module selection and optional native-file proposals
- [`go_package_probe`](/reference/prelude/go_package_probe): generated offline
  package and import evaluation against settled versions
- [`go_package_dependencies`](/reference/prelude/go_package_dependencies):
  generated consumer-scoped native module cache and dependency inputs
- [`go_source`](/reference/prelude/go_source): reusable Go package sources,
  embedded files, data, and dependency metadata
- [`go_library`](/reference/prelude/go_library): Go package archive with cgo,
  build constraint, sanitizer, coverage, and cross-compilation controls
- [`go_binary`](/reference/prelude/go_binary): runnable Go executable or
  exported native library
- [`go_test`](/reference/prelude/go_test): compiled Go tests with exact
  filtering, normalized results, native events, and coverage

## Blood target kinds

A `workspace.blood` or `package.blood` needs no declaration. See the
[Blood page](/guide/graph/blood).

- [`blood_workspace`](/reference/prelude/blood_workspace): finds the packages of a
  workspace and creates the targets below
- [`blood_binary`](/reference/prelude/blood_binary): program of a package
- [`blood_package`](/reference/prelude/blood_package): check of a package
- [`blood_test`](/reference/prelude/blood_test): tests of a package
- [`blood_toolchain`](/reference/prelude/blood_toolchain): the compiler that the
  workspace names
- [`blood_packages`](/reference/prelude/blood_packages): packages from outside the
  project

## C target kinds

- [`c_library`](/reference/prelude/c_library): C and C++ static
  library provider consumed by native target kinds

## LLVM target kinds

- [`llvm_binary`](/reference/prelude/llvm_binary): polyglot native executable
  linked through content-addressed LLVM IR partitioning and distributed ThinLTO
  across C, C++, Zig, and Rust dependencies

## CMake target kinds

- [`cmake_native_workspace`](/reference/prelude/cmake_native_workspace):
  discovered CMake project that emits one `cmake_project` per library or
  executable and one `cmake_test` for its CTest suite
- [`cmake_project`](/reference/prelude/cmake_project): coarse uncached CMake
  configure and build boundary with explicitly declared products
- [`cmake_test`](/reference/prelude/cmake_test): path-bound local CMake build
  tree and uncached CTest or explicit native test targets with suite-level results
- [`cmake_workspace`](/reference/prelude/cmake_workspace): checked configured
  graph snapshot imported as queryable targets
- [`cmake_target`](/reference/prelude/cmake_target): resolver-generated
  logical CMake target metadata

## Zig target kinds

For package resolution, see [package sources](/reference/prelude/zig_package_source), [package probes](/reference/prelude/zig_package_probe), [dependency updates](/reference/prelude/zig_dependency_update) and [manifest proposals](/reference/prelude/zig_manifest_proposal). For generated code, see [generated libraries](/reference/prelude/zig_generated_library).

Compiled Zig targets select LLVM by default and require a compiler with LLVM
support for the chosen target. Explicit `-fno-llvm` options are preserved but
disable compilation and documentation caching because self-hosted backend
outputs may not be byte reproducible. Unstripped compilations also bypass the
cache because LLVM debug metadata may differ. Enable stripping explicitly to
permit LLVM caching; debug information is never removed automatically.
Compilation and C header translation with `@response` arguments bypass the
cache because response files can name additional options and inputs. See the
[Zig page](/guide/graph/zig).

- [`zig_dependencies`](/reference/prelude/zig_dependencies): locked Zig
  package graph imported from `build.zig.zon`
- [`zig_package`](/reference/prelude/zig_package): one content-identified Zig
  package lowered into a module provider
- [`zig_library`](/reference/prelude/zig_library): Zig module provider
  compiled at the use site by downstream Zig targets
- [`zig_c_library`](/reference/prelude/zig_c_library): Zig module
  generated from C provider headers
- [`zig_options`](/reference/prelude/zig_options): Zig module of
  build-time constants, like a `build.zig` options step
- [`zig_binary`](/reference/prelude/zig_binary): Zig executable built
  from a root module, Zig module dependencies, and C provider dependencies
- [`zig_static_library`](/reference/prelude/zig_static_library): Zig
  static library exposed to native linkers
- [`zig_shared_library`](/reference/prelude/zig_shared_library): Zig
  shared library exposed to native linkers and Android packaging
- [`zig_test`](/reference/prelude/zig_test): Zig test target compiled
  and run through Struo's test verb
- [`zig_configure`](/reference/prelude/zig_configure): configured Zig
  library target using Struo-native target attributes
- [`zig_configure_binary`](/reference/prelude/zig_configure_binary):
  configured Zig executable target using Struo-native target attributes
- [`zig_configure_test`](/reference/prelude/zig_configure_test):
  configured Zig test target using Struo-native target attributes
