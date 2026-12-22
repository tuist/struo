# Modules

Struo graph modules are Starlark files that export graph primitives. The primary
exported primitive is a target kind: a schema, an optional resolver that expands
locked dependency metadata into targets, and an optional implementation that
turns one target into cacheable actions. Built-in and project target kinds use
the same public contract, so a project can add a target kind without changing
Struo itself.

## Resolvers can report selected dependencies

A target kind can emit a non-configurable `_dependency_inventory` attribute of
type `map<string, string>` on its generated targets, or `_dependency_inventories`
of type `list<map<string, string>>` when one target consumes several packages.
Both attributes can coexist and use the same record contract. Infrastructure
providers receive this metadata only when their event service advertises
`dependency_inventory.v1`.

Every record includes `resolver_id`, a 64-character hexadecimal SHA-256
fingerprint of the resolver instance, and `resolver_family`, a nonempty versioned
selection/mapping contract of at most 128 bytes. A coverage-only record omits
`name` or sets it to an empty string. It records the resolver's coverage even
when the selected graph has no third-party dependencies.

A record can set `complete` to the string `"false"` when its adapter cannot
enumerate all of its selected dependencies. This makes the whole selected
root's report incomplete while retaining its known packages and coverage.
An absent value or `"true"` permits completeness; any other value makes the
report incomplete. This is resolver metadata, not a provider-specific switch.

A package record additionally sets `namespace`, `name`, `version`, `source_id`
and optionally `revision`. `namespace` and `name` must be nonempty. Use the
exact resolved version, or an empty string for an unversioned source.
`source_id` is the lowercase hexadecimal SHA-256 of a versioned, canonical,
credential-free source identity. Keep source URLs, credentials and local paths
out of the record. The identity key includes all five package fields, preserving
different sources and versions while deduplicating host/target instances.

Set `osv_ecosystem`, `osv_name` and `osv_version` together only when the resolver
establishes the corresponding public advisory coordinate. The Rust core does
not infer ecosystem mappings or interpret namespace/family names. For example,
Cargo emits `crates.io` only for verified public crates.io packages; it reports
private registry, Git and path dependencies without that coordinate.

Resolvers can also set `license_declaration` and `license_provenance` together
when metadata from the exact resolved source and version declares a license.
Preserve the declaration verbatim, including SPDX `AND`, `OR`, `WITH` and
parentheses. Do not turn an expression into an unordered list. Provenance is a
metadata locator such as `Cargo.toml#package.license`, without source URLs or
absolute paths. Both values require a non-whitespace character, at most 1,024
UTF-8 bytes and no control characters. Invalid optional license metadata is
omitted without discarding the dependency identity.

Cargo reports resolved package declarations, including private sources. npm
reports declarations from exact pinned lock entries, including private sources,
with provenance `package-lock.json#packages.license`. Installed JavaScript
packages and CocoaPods can report declarations from their installed manifests.
Other resolvers leave them absent. A missing declaration is **Not reported**; a license-file
path alone is not a declaration. No license-file matching or compliance gate
runs. The Rust core transports declarations without interpreting the ecosystem
or rewriting expressions. Providers receive this optional metadata only with
the separately negotiated `dependency_inventory.declared_license.v1` feature.

Built-in resolvers report these families:

| Family | Selected dependency inventory | Public OSV mapping |
| --- | --- | --- |
| `cargo.v1` | Cargo packages, excluding workspace members | Verified crates.io sources without replacement |
| `javascript.v1` | Packages in the selected member's locked installation | Integrity-pinned npm registry tarballs |
| `gradle.v1` | Selected Maven components and versions, after conflict resolution | Integrity-pinned Maven Central artifacts with an established origin |
| `mix.v1` | Selected Hex, Git and local path packages | Verified public Hex acquisition |
| `swiftpm.v1` | Packages from the settled SwiftPM selection, including host tools | None; source-control, registry and local pins retain native identities |
| `go.v1` | Modules reached by the selected package's import probe, excluding workspace modules; explicit vendor dependency sets report their declared modules | Checksum-authenticated public proxy modules without identity-changing replacements or private-source policy; no public mapping for vendor snapshots |
| `zig.v1` | Selected Zig package modules and source-only archives | None; Zig content identities or local source paths distinguish packages |
| `bazel.v1` | Repositories consumed by selected actions, including BCR modules and Cargo extension packages | Verified public crates.io extension packages only; no inferred mapping from BCR names |
| `javascript-installed.v1` | Installed package manifests read from Nx and Turbo task installation trees; always partial | None; an installed manifest does not establish a public registry origin |
| `cocoapods.v1` | Exact-name installed podspecs for selected CocoaPods native targets; always partial | None; private and public spec sources are not inferred |
| `apple-prebuilt.v1` | Referenced XCFramework and artifact-bundle imports without settled package identities; always partial | None; bundle names do not establish package versions |
| `cmake.v1`, `dockerfile.v1`, `react-native-native.v1` | Explicit incomplete coverage for opaque native execution | None; these adapters do not enumerate their native packages |

Versions are empty for sources without an exact version. Go replacements use
their effective source module and version; version-only replacements can retain
the public coordinate for that effective version. Gradle components with several
possible acquisition origins retain a native fingerprint of the sanitized
candidate origins and integrity, without a public mapping. Zig source-only
archives use their declared alias and an empty version. Legacy SwiftPM lowering
without settled pins is outside this coverage. Unmapped packages must appear as
unscanned, never as clean.

Native build support does not imply exhaustive package inventory coverage.
Nx and Turbo report installed manifest versions, not possibly stale lockfile
versions, and leave coverage partial. Their bounded scan includes nested and
scoped packages and pnpm/Bun stores, skips symlinked package trees, and does not
infer packages for custom dependency patterns. CocoaPods targets without an
exact matching installed podspec retain incomplete coverage. Prebuilt bundle
imports retain their native names and source fingerprints without invented
versions. Existing settled package annotations take precedence on those imports.

CMake, Dockerfile and delegated React Native native builds explicitly mark
their coverage incomplete. In particular, a Dockerfile's `RUN` commands do not
reveal the packages installed in its image. These markers prevent a reporting
resolver elsewhere in a mixed build from turning unknown coverage into a
complete empty inventory. Bazel repository extensions without identified
package metadata also remain incomplete. A complete report describes the
stated resolver coverage, not every third-party input to a build.

All identity values must be strings of at most 1,024 UTF-8 bytes without control
characters, and a record can contain at most 16 fields. Invalid or conflicting
identity records make the report incomplete. Conflicting license declarations
for one identity are omitted without changing dependency completeness. Struo
walks the selected root's ordinary and named-role dependency edges, excluding
definition/acquisition gates. Emit metadata on targets reachable by those edges,
including deferred replacements.
The client preserves it across graph reuse and whole-build receipts. Inventory
metadata does not change action identity. Missing metadata does not imply that
the selected build has no dependencies outside the reported resolver coverage.

## Go workspace resolution

The experimental Go workspace resolver uses typed deferred targets to settle
native requirements before publishing package actions. Its resolver-owned
`go_module_metadata` targets acquire one explicitly requested manifest;
`go_resolved_graph` records the settled mapping. `go_package_probe` evaluates
files and imports offline against that mapping, and `go_package_dependencies`
assembles a native-layout module cache for one consumer. These kinds are
implementation records, not alternatives to declaring `go_workspace` or
ordinary Go package targets. Metadata/source authentication uses native
checksums, while version selection stays in Starlark. Incomplete deferred
catalogs fail graph inspection and test selection instead of omitting targets.
`go_resolved_graph.deps` accepts both `go_package` and `go_resolution`
providers. Native root builds settle test-import metadata through readiness
dependencies without compiling test binaries, so subsequent read-only queries
include the complete test graph. Cold queries do not execute missing producers.
`go_workspace` accepts non-configurable `goos`, `goarch`, `tags` and `cgo`
attributes for consistent source selection and compilation. Unset platform and
cgo values use effective Go settings; tags default to an empty list. Struo owns
module mapping, import traversal and embed expansion, using Go's `go/build`
library for source constraints and cgo directives rather than invoking native
graph-loading commands.
The seed exposes its ready promise and the `go_` and `go-module-` selectors;
it does not establish package names through a pre-selection native catalog.
The post-MVS authenticated package probe assigns the actual package/test names.
See [`go_workspace`](/reference/prelude/go_workspace) for current limits.

### Go requirement previews

The experimental `go_module_resolution` kind accepts `manifest` (default
`go.mod`), `workspace_file`, `go`, `upgrade_versions`, and `propose_updates`
(default `false`).
With `propose_updates = true`, standalone modules and workspaces emit native
manifest and checksum copies beneath the settled result's `proposed` output directory.
Starlark reconciles root requirements with MVS, retaining selected versions as
explicit roots and marking newly added requirements indirect. It repeats
metadata acquisition and selection until the proposed requirements settle.
Existing comments, directives and historical checksum records are preserved.

Standalone previews can request canonical exact upgrades of already declared
requirements with `upgrade_versions`:

```toml
[target.attrs]
propose_updates = true

[target.attrs.upgrade_versions]
"example.com/library" = "v1.2.3"
```

Starlark changes those operation roots and reconciles transitive upgrades. For
legacy unpruned graphs it first resolves the original selection, retaining its
versions as floors without retaining superseded root edges. The settled graph
must select each requested version exactly; it does
not silently choose a higher version. Requests for undeclared modules, downgrades,
version queries and workspace operations fail with structured repairs. This is
an exact-upgrade subset of `go get`, not its package discovery or reverse-dependency
downgrade algorithm.

The default operation is conservative graph reconciliation. The separate
`operation = "tidy"` derives standalone Go 1.18+ requirements and directness
from known package providers, removes unused requirements and prunes unused
checksums. These native update semantics remain unsupported:

- Tidy cannot discover an undeclared module version, reconcile legacy
  compatibility graphs, or load `tool` and `ignore` directives.
- `go get` also discovers undeclared modules, accepts version queries and can
  downgrade reverse dependencies to satisfy a request. `upgrade_versions` does
  not implement those operations or workspace requests.
- `go work sync` derives each member's requirements from its package and test
  imports. Previews use declared dependency closures instead, so applying a
  preview does not replace native workspace synchronization.

Workspace members retain only requirements from their own declared dependency
closure, upgraded to the workspace-selected versions. Unrelated member roots
are not copied into their manifests. Members whose requirements change also
receive authenticated source and manifest checksums for their selected closure
in their own `go.sum`, using replacement module identities where applicable.
Historical checksum records and the workspace file are preserved. Newly acquired
checksums are also recorded in `go.work.sum`.

Missing checksums are acquired by exact-version native Go requests, using the
configured module proxy, checksum database and private-module policy. Existing
supported checksum pins are always verified. Source archive checksums are
acquired only for the final selected module versions. Disabling the checksum
database explicitly retains native Go's trust-on-first-use behavior.

Ordinary resolution still rejects missing checksums and requirements that need
updating. Preview builds never mutate source files. They also emit
`transaction.json` next to `proposed`, with original native-input and parsed
configuration preimages, including explicitly observed absent checksum files.
Use `struo edit sources --file <transaction.json> --outputs <result-directory>
--check` to validate without changes. Omit `--check` only to explicitly apply
the proposal while other source writers are quiescent. Changed inputs reject
the whole proposal. Publication is recoverable, not a multi-file atomic rename.

The resolver-owned `go_resolved_graph` carries proposed bytes in
`proposed_files` and original input guards in `source_guards`, alongside
`resolution` and `_default_test_roots`. Import-derived proposals also carry
shallow directory guards in JSON-encoded `source_directories`.
`go_module_resolution(operation = "tidy", propose_updates = true)` scans native
all-build-tags imports for a standalone Go 1.18+ module with known providers,
removes unused requirements, recomputes directness and prunes unused sums.
Workspace sync, legacy compatibility, tool/ignore directives and discovery of
missing providers remain unsupported and fail explicitly. Generated
`go_package_probe(all_tags = true)` records separate ordinary/test import sets
without native solving. Main roots are enumerated first; excluded trees and
dependency packages are scanned only when requested by the Starlark resolver.
Reached providers load their exact manifest requirements before following
deeper imports. Loaded-only test dependencies are promoted by import depth,
so nearer requirements can supply farther versions without redundant roots.
Directory guards include existing empty directories, so new imports cannot
bypass an outstanding proposal's preconditions.
`go_module` accepts resolver-owned `_go_checksums` for authenticated sums
acquired before publication, without requiring a source `go.sum` mutation.
Generated Go targets carry `_go_toolchain` observations and acquisition targets
also carry `_go_download_policy`. These resolver-owned maps retain the selected
driver identity and effective nonsecret verification policy through deferred
expansion, rather than probing native commands again during action analysis.
Package probes use `_affected_srcs` to select tests conservatively for module
manifest changes. Their staging inventory is broader than test ownership;
generated package targets retain precise source, embed and runtime-data edges.

Built-in analysis loads the target-kind families needed by the graph together
with their helper dependencies. Workspace module identifier references to
exported built-in helpers also load those helpers' owning families and declared
dependencies, even when every selected target kind is custom. Names in comments
and string literals do not select families. Shared, ecosystem-neutral utilities remain
available across families; toolchain-specific helpers do not need to be loaded
for unrelated targets. This keeps analysis work proportional to the graph
without changing the schemas available through discovery.

Struo caches evaluated target-kind and native-project schemas between
invocations. Changes to module source or the Struo executable invalidate these
records. Missing, corrupt, or unwritable cache entries do not prevent schema
queries or builds: Struo evaluates the modules again. Clearing the cache also
forces evaluation on the next invocation.

Workspace schema discovery shares one built-in prelude evaluation between
target-kind and native-project discovery. Struo records built-in target kinds
before evaluating workspace declarations, so a workspace declaration cannot
hide a duplicate built-in kind. Workspace examples still resolve relative to
their module package.

Bazel workspace seeds accept a nonconfigurable `env` map, forwarded to
discovery, analysis, generated targets, and execution. Empty values override
inherited host variables, while native action environments from `aquery` take
precedence. The default executable falls back to `bazelisk` only when `bazel`
is missing; custom executable names and paths are never silently replaced. See
[`bazel_workspace`](/reference/prelude/bazel_workspace).

When `resolver_inputs` supplies `MODULE.bazel`, `bazel_workspace` uses experimental
graph-owned module selection instead of native Bazel selection. Configure
`native_tool` with the pinned Bazel 9.3.3 `install_base`, compiled `bridge`,
`driver` and real `python` interpreter. The corresponding
`STRUO_BAZEL_INSTALL_BASE`, `STRUO_BAZEL_BRIDGE_CLASSPATH`, `STRUO_BAZEL_DRIVER`
and `STRUO_BAZEL_PYTHON` environment variables fill missing entries.
The native bridge runs locally with the parent environment cleared. If the
interpreter needs a library directory to start, declare it explicitly on the
workspace seed, for example:

```toml
[target.attrs.native_tool_env]
LD_LIBRARY_PATH = "/opt/python/3.13/lib"
```

This map overrides corresponding `env` entries for the bridge launcher only.
It does not change the Bazel JVM, Bazel's client environment, or the environment
of owned spawn actions. The JVM uses the declared `env` with a UTF-8 locale
by default. Install the interpreter, its libraries, the bridge, and the
pinned Bazel installation on the same host at readable paths. Native evaluation
is uncached. If an owned spawn also uses these files, declare them separately
in `toolchain_inputs` for the spawn's cache key.

If a workspace supplies a local `bazel_tools` module, the graph can load
without the bridge, but native analysis still requires all four settings.
`native_flags` accepts `--host_platform`, `--platforms`, `--cpu`,
`--compilation_mode`, `--repo_env` and `--action_env`, each with `=value`.
Output protocol flags are controller-owned and rejected. The package's
`.bazelrc` is read even when omitted from `resolver_inputs`. Only unconditional
`common`, `build`, and `test` entries with supported options are admitted. See
the [Bazel workspace reference](/docs/reference/prelude/bazel_workspace) for
the option list and command scopes.
Repository evaluation preserves ordered `--repo_env` overrides. Inherited
`--repo_env=NAME` values come only from the declared `env` map, not the host's
ambient environment.

The experimental production route accepts package-contained
`local_path_override` sources, registry archives and direct `use_repo_rule`
declarations, plus regular module extensions. Include every local
module declaration in `resolver_inputs`.
Registry source metadata follows the registry that supplied the selected MODULE,
not hints from an unrelated lock entry. Archives, remote patches, overlays and the
selected MODULE are individually checksum-verified graph downloads. A native
repository evaluator consumes their staged cache trees to preserve extraction
and patch semantics without invoking native module selection. Remote patches
retain their order in the registry metadata, including across deferred expansion.
Repository trees are individual graph producers, demanded by per-target analysis. Fresh direct
`bz_` selectors discover their definitions without building unrelated rules.
Native query, action analysis and output selection run uncached with read-only
workspace confinement and denied network. Main-workspace staging includes binary
sources and tracks namespace changes; each stage replaces its previous tree.
Default, hidden and validation outputs select the action closure, excluding
unrequested output groups. `_graph_actions`, `_graph_outputs` and
`_graph_repositories` retain that resolver-owned contract on generated targets.
Local repository producers retain workspace source ownership. Affected selection
is conservative because native analysis can read the staged workspace.

Direct repository rules are separate demanded producers. Their load labels and
attribute labels resolve in the declaring module's mapping, and dictionary
arguments retain declaration order. Invalid unused rule load labels do not block
unrelated consumers. Root declarations can use `@//`; dependencies must use
`@@//` to name the canonical main repository. Contained unused dangling links
survive repository publication and deferred input enumeration; escaping links
remain invalid.

Regular module extensions evaluate only when a consumer needs one of their
repositories. The native evaluator receives the selected module graph and the
original lockfile JSON, retaining locked repository dictionary order. Its result
defines individual repository producers; unused repository implementations and
unrelated extensions do not run. Canonical references can demand unimported
repositories, including references from another generated repository rule.
Generated repositories retain the full sibling mapping. Extension evaluation
remains uncached and does not publish lockfile updates.

Registry Git/local-path
source types, graph-owned test/run execution, and complete native action
compatibility remain unsupported.
The authentic embedded tools module is read when not overridden,
but its complete extension closure has not been certified.
These cases never fall back to native module selection. WORKSPACE-only seeds
return `bazel_workspace_resolution_unsupported` before native discovery or
resolution because graph-owned WORKSPACE declarations and macros are not yet
implemented. Migrate dependency declarations to `MODULE.bazel` and include it in
`resolver_inputs`. Native executable
analysis is authority-incomplete and does not certify read-only graph replay or
portable cached build definitions. A build never publishes a native lockfile.

Bazel workspace `test_query` selects default test roots independently of build
targets. Only enumerated test rules returned by the query become default test
roots; explicit test requests are unchanged. Native test command filters are
not inferred from `.bazelrc`.

Bazel owned actions use declared inputs, outputs and environments. Complete
`toolchain_inputs` fingerprint implicit host toolchain dependencies before
enabling spawn caching. Fresh spawns remove their declared outputs before
execution, matching native Bazel; cache hits restore them instead.
Graph-owned Bazel builds materialize runfiles as relative symlinks and retain
absolute locations in `MANIFEST` for consumers that resolve entries from
other working directories. Runfiles-consuming spawns can reuse cached results
in the same checkout when the manifest and referents are unchanged. Identical
inputs in another checkout use a different key because the manifest contains
that checkout's paths. Graph-owned test, run and coverage execution
remain unsupported, including when `coverage_per_test` is enabled. Required
unsupported native actions fail explicitly instead of delegating to native
dependency selection. These declarations do not provide hermetic remote
execution or cross-host cache portability.

`bazel_module_resolution` is an experimental metadata-only target. It evaluates
the declared `MODULE.bazel` dependencies in Starlark, acquires registry module
files as bounded graph actions, and repeats selection until the module graph
settles. The outputs are `selection.json`, `extension_catalog.json`, a candidate
`MODULE.bazel.lock`, and `source_transaction.json`. The catalog derives extension
identities in native breadth-first order. Selection also retains `registry_origins`
for selected registry modules, with the successful MODULE URL and its exact-byte
SHA-256, excluding superseded metadata. The catalog disambiguates native repository prefixes,
and retains usage owners, imports, tags and isolated usage keys. Direct
`use_repo_rule` calls retain their defining module and raw arguments, separately
from typed native repository specifications. Uncalled repository-rule proxies do
not create repositories. Repository overrides and injections fail explicitly.
Catalog construction does not evaluate extensions or instantiate repository rules.
Ordered `registries`, native format-28
registry hashes, an explicit `refresh_identity`, and `cache_only` control metadata
acquisition. The generated `bazel_module_metadata` stages are concrete graph
targets, not native Bazel resolver invocations. A runnable starter is available
through `struo query example bazel_module_resolution bazel-module-resolution`.

Resolver-owned `bazel_module_metadata` stages also support experimental native
evaluation. Their `_native_tool`, `_native_request`, `_native_files` and
`_native_trees` attributes describe a selected operation and its staged inputs.
Main-file sources are normalized package-relative paths, including dotfiles;
ready-tree sources are workspace-relative producer outputs.
Direct repository calls preserve their declaring module when native attribute
typechecking resolves relative and apparent labels. Their raw arguments are
distinct from already typed repository specifications.
The `native` phase runs uncached with `read-only-workspace` and denied network
access, captures a result archive and receipt, and extracts a declared result
tree. Executors without OS confinement reject the command. A `native_result`
stage copies a validated producer tree from `_native_result_path`; these stages
may depend on other metadata stages. The deferred controller requests only
known pending producers, checks each completed repository identity, and reruns
after readiness changes. Nonzero native outcomes remain errors. The local-module
production route uses these stages; broader dependency assembly is unfinished.

A `"not found"` registry hash preserves the native lockfile's recorded absence and
advances to the next registry without contacting that URL. Changing
`refresh_identity` refreshes acquisition observations, not these native locked
absences. Overrides must name modules present in the discovered graph.

Candidate locks retain unknown fields and existing extension, yanked-version and
facts records without reevaluating them. Registry observations update SHA-256 or
recorded-absence entries. Local `file:` registry entries are omitted from the
candidate, matching native writeback. Existing locks must be included in
`resolver_inputs`. Applying the candidate is explicit through `struo edit sources`
with the transaction file and its output directory; `--check` validates without
writing. The transaction guards the original MODULE, lock or lock absence, and
workspace/package configuration bytes. Concurrent edits or altered candidate
bytes reject application. A build never writes the source lockfile.

This target does not replace `bazel_workspace`. It does not yet inject native
built-in modules, check yanked versions, execute extensions or repository rules,
or fetch source repositories. Non-registry overrides and patched module metadata
fail explicitly. It never edits native manifests or lockfiles implicitly.
Metadata query replay and cache restoration require the original recorded
observations; missing retained bytes do not authorize a fresh fetch.

Built-in Apple target kinds use Xcode tool discovery on macOS and the registered
xtool Darwin Swift SDK on Linux. The existing `xcode_developer_dir` attribute
pins Xcode's `Developer` directory on macOS or a Darwin SDK bundle's `Developer`
directory on Linux. Linux iOS device targets default to ARM64, independently of
host architecture; `archs` still overrides library architectures. Compiler,
SDK, resource-tool, and environment identities partition Linux action caches.
Signing actions invoke `rcodesign` with ad-hoc signing and no timestamp service.
Providers, action declarations, and resource budgeting are unchanged. The
Linux starter is discoverable through `struo query example apple_application
apple-application-linux`, and the same example is available through MCP.
See [Build iOS Applications on Linux](/guide/graph/apple/linux) for setup and
unsupported macOS runtime and resolver workflows.

On macOS, mixed-language `apple_framework` links using `-Xlinker -all_load`
can omit a redundant `-framework` option when the first framework search
directory names the exact archive already supplied by a typed dependency.
If another linker option can change the lookup, Struo leaves the flags intact.

A Swift-only `apple_framework` link using `-Xlinker -ObjC` or
`-Xlinker -all_load` instead keeps the named occurrence and omits the redundant
direct archive argument. This applies to framework names from `linkopts` and
from `sdk_frameworks`, including those inherited from dependencies. The archive
remains a build input, and explicit force-load arguments are preserved. If the
link's ordered framework search paths do not establish that both operands name
the same archive, Struo leaves both intact.

The `apple_framework` provider preserves `swift_testing` and `xctest_support`
requirements from its own attributes and dependency providers, for both Swift-only
and mixed-language frameworks. Consumers use these booleans to retain the selected
platform's Developer search paths when importing a module that requires Testing
or XCTest, including through a Swift package or another framework.
Applications also retain these paths in compilation, separate module emission,
and linking when a dependency provider requires either testing module.

Imported dynamic frameworks may carry the resolver-owned
`_xcode_linker_response` map of string lists. It preserves ordered `flags`,
`prefix` and `suffix` options, with a single `working_directory` entry naming
the native project source root relative to the workspace. Outer response paths
are already workspace-relative; nested includes resolve from that same native
working directory, not the containing response file. Expansion uses Swift's
response tokenizer, rejects cycles and paths outside the workspace, and tracks
every included file as an action input. Relative archive, object, search-directory
and file-bearing linker operands inside responses also use the native project
working directory; runtime install names such as `@loader_path` stay unchanged.
Response-derived `-filelist` options are rejected because their listed object
inputs are not tracked; pass archive and object paths explicitly instead.
This field is not an authored linker override and cannot replace Struo's managed
Swift output paths.

Imported applications retain combined Swift compilation and linking when
response arguments include driver options outside the supported split contract.
This preserves compiler effects such as sanitizer instrumentation rather than
silently applying them only while linking. The split contract forwards profile
generation and coverage mapping to compilation, while linker-only response edits
can reuse compilation.

Imported Xcode libraries, applications and extensions track nested Swift compiler
response files as action inputs, including when native debug generation is
disabled. Editing only a response file invalidates the affected compilation.
Swift-only frameworks continue to reject compiler response arguments that could
replace managed header outputs.

Native Xcode compiler paths on `apple_library`, `apple_framework`,
`apple_executable`, `apple_application`, and `apple_test_bundle` may retain
two non-configurable resolver-owned maps. `_xcode_xcframework_search_inputs`
maps selected compiler input paths to their containing XCFramework bundle.
`_xcode_product_modulemaps` maps each compiler flag attribute to a map of
string-encoded flag indices and native producer references. The
`modulemap_products` dependency role supplies those producers' Clang interfaces
without adding link dependencies. Library and framework producers carry the
non-configurable boolean `_xcode_provides_product_modulemap`. These fields
preserve native product-path lookup and compiler inputs; they are not authored
compiler overrides.

For `apple_framework`, compiled asset catalogs ship as `Assets.car`. Any
metadata the catalog compiler emits is merged into the framework's `Info.plist`
before signing. The compiler's partial plist is not a bundle resource.

Apple bundle target kinds preserve embedded framework trees, including versioned
macOS frameworks. Framework signing declares the complete signed tree as its
output instead of assuming where the signature lives. macOS applications expose
`app_executable` under `Contents/MacOS`, place their property list and signature
under `Contents`, and embed frameworks under `Contents/Frameworks`. Application
resources, asset catalogs, and dependency resource bundles use
`Contents/Resources`, as do dependency resource bundles inside macOS test bundles.
The `macosx` platform alias uses the same application layout. Native Xcode
application script settings describe these paths too. iOS application paths
are unchanged. `app_files` retains the selected platform's paths, so consumers
should use the provider rather than constructing an executable path.

Native Xcode `apple_application` targets, including extension and system
extension bundles lowered to that kind, may carry
`_frameworks_without_embedded_headers`, a non-configurable, resolver-owned
`list<string>` that defaults to `[]`. It contains dependency references or
framework bundle basenames from matching Frameworks copy entries marked
`RemoveHeadersOnCopy`. The effective native
`REMOVE_HEADERS_FROM_EMBEDDED_BUNDLES=NO` setting disables the filtering even
when an entry is marked; otherwise the marked copy omits every `Headers`,
`PrivateHeaders`, `Modules`, and `*.tbd` entry at any depth of the framework,
including inside nested bundles, before signing, as Xcode's copy does. This
field does not select which frameworks to embed and does not change the
original framework or its compile and link interfaces.

An existing generated macOS application with a root `Info.plist` is removed
before rebuilding, preventing legacy flat files from invalidating its signature.
The `apple-application-macos` starter is available through target-kind example
discovery. Builds remain ad-hoc signed; Developer ID signing and notarization
must operate on a private copy outside the cached graph.
Resource `.bundle` and `.help` directories retain their complete trees, including
when discovered inside synchronized Xcode groups. Ordinary files in synchronized
groups become bundle resources even if they have an unknown extension or no
extension. Membership exceptions and excluded or included filename settings
still apply. Entitlements files do not become resources through implicit
membership; explicit Resources build-phase entries are unaffected. Explicit
folder references preserve their directory names and contents rather than
compiling source files found inside them. The Xcode resolver marks imported
resource paths as literal (`_literal_resources`); resource globs declared in
Apple target manifests keep their usual meaning.

Native Xcode build phases receive dependency products in `BUILT_PRODUCTS_DIR`,
including transitive runtime frameworks and the executable from a package tool
represented as an application. Declared product inputs also retain their native
subdirectory layout. Scripts receive the selected developer and toolchain paths.
Package tools declared through target dependencies are resolved even when the
package does not export a separate executable product.

Swift package targets use single-worker batch compilation unless they request
whole-module optimization. Explicit package compiler flags follow the defaults,
so a package can still disable batching.

Packages imported from Xcode use the Debug package configuration when the
selected Xcode configuration name contains `debug` or `development`, ignoring
case, and Release otherwise. This matches Swift Build, independently of native
project optimization settings or compilation conditions. The mapped package
configuration controls both the automatic `DEBUG` definition and conditional
Swift and C-family settings declared in the package manifest, including macro
targets and their host dependencies.

Xcode imports preserve Swift language settings, including bare-slash regular
expressions, strict concurrency, and approachable concurrency defaults. Explicit
feature overrides take precedence over defaults. On macOS, string catalogs
compile into localized `.strings` and `.stringsdict` resources. Code targets
that enable `STRING_CATALOG_GENERATE_SYMBOLS` also compile the generated Swift
symbols; catalogs inside localized variant directories do not generate symbols.
AppleScript resources compile from `.applescript` into `.scpt` files with
`osacompile` on macOS. Scripting dictionaries remain `.sdef` bundle resources.

macOS XCTest bundles run through Xcode's `test-without-building` harness,
with or without an application host, using the binaries built by Struo.
Swift Testing-only bundles continue to use the structured event-stream runner.
The generated test-run configuration is cacheable and deterministic; test
execution continues to run fresh.
Test settings come from each scheme's default test plan, or its first plan
when no default is marked. Alternative plans do not add exclusions or arguments.
For imported Xcode tests, `TEST_HOST` names the unit test host and
`TEST_TARGET_NAME` names the application under UI test. When Struo resolves
that application, other app dependencies, such as a watchOS companion, do not
compete with it for the host role.

`apple_test_bundle` accepts runtime executables through `test_tools`, separately
from linked dependencies and host applications. Swift package imports populate
this role with first-party executables. Swift package `process` resources
flatten ordinary files while preserving localized and compiler-managed bundles;
`copy` directories retain their hierarchy. Xcode imports accept `build_settings`
overrides after native settings and preserve only test exclusions shared by all
scheme references to a bundle. Completed passing or failed XCTest inventories supersede
conditional source declarations only when their totals match observed cases.

For simulator `apple_test_bundle` targets, set `STRUO_APPLE_SIMULATOR_UDID`
to use an explicit simulator without runtime or device lookup. Otherwise
Struo finds or creates a simulator. The selection step uses `/usr/bin:/bin`
for its system utilities rather than relying on the shell's default search
path.

On macOS, an explicit `CODE_SIGNING_ALLOWED=NO` omits signing entitlements and
the expanded signing identity from imported targets. Struo still seals bundles
ad hoc for local integrity checks. This configuration disables capabilities
that require authorized signing; it does not grant access to those capabilities.

For `apple_application` simulator builds, including app extensions, the optional
`entitlements` string names a plist and is unset by default. Imported Xcode
targets take this path from `CODE_SIGN_ENTITLEMENTS`. When a file is configured,
the ad hoc signature carries a separate, empty entitlement dictionary. The
processed entitlements stay in the executable's simulated XML and DER sections.
Without a file, the signature omits entitlements. This does not grant signing
capabilities or change device or macOS signing. Simulator entitlements still
require an Apple execution platform that supports DER encoding.

Rust build scripts compile for the execution host with the same effective
`debug_assertions` setting as their consuming crate. An explicit
`-C debug-assertions` setting takes precedence; otherwise assertions are enabled
at optimization level `0` and disabled at other levels, including `-O`.
Repeated settings use the last value, matching `rustc`. Hand-authored target
`rustc_flags` contribute only this derived setting to the build-script compiler.
Cargo resolvers also set `_cargo_build_script_flags` from Cargo's effective
host compiler configuration. Without an explicit target, this includes the same
configured rustflags as other Cargo artifacts. With an explicit target, even
the host triple, it stays empty so target flags do not leak into host tools.
The resolver sets generated `rustc_flags` from encoded environment flags,
plain environment flags, triple plus matching cfg tables, or build defaults,
in that precedence order. It appends `dep_rustc_flags` only to external
dependencies and preserves their existing host panic filtering.
Configuration flags reach the build script's `CARGO_ENCODED_RUSTFLAGS` through
the consuming crate's `rustc_flags`; `_cargo_profile_flags` stay separate.
Cargo resolvers retain profile debug state in `_cargo_profile_debug` and the
presence of a profile `strip` setting in `_cargo_profile_strip_explicit`.
Rust dependency providers carry `cargo_profile_debug`, including debug info
requested through compiler flags. During action lowering, a unit with no
explicit strip setting and no debug info adds `-C strip=debuginfo` only if its
immediate dependencies also disable debug info. Unknown dependency debug state
prevents implicit stripping. Hand-authored targets default to no implicit
stripping. Explicit profile settings lower to `-C strip=none`, `debuginfo`, or
`symbols`; compiler flags follow them and take precedence.
See [Cargo compiler flags](/guide/graph/rust#cargo-compiler-flags) for supported
predicates, environment list merging, and configuration limits.
Build-script `OPT_LEVEL` and `DEBUG` environment variables describe the crate's
optimization and debug information, not the build-script executable's profile.

## Gradle dependency graphs

[`gradle_workspace`](/reference/prelude/gradle_workspace) discovers the main
`compileJava` target of a supported single-project Java build. Struo evaluates
bounded Groovy and Kotlin DSL declarations directly, without invoking Gradle or
Java to load the graph. Native build scripts, settings, properties, catalogs,
locks and verification metadata are tracked as configuration text. Sources and
resources are inventoried separately as bytes. Gradle discovery defers to
explicit `react_native_android_application` targets whose `srcs` cover a build
script after subtracting `exclude_srcs`, without suppressing discovery of
excluded or unrelated projects. The resolver publishes
`compileJava` and its `compileClasspath` promise;
[`gradle_java_compile`](/reference/prelude/gradle_java_compile) invokes `javac`
directly once that classpath settles. Runtime-only dependencies do not block
compilation. The result is a deterministic classes-only archive, not the
project's configured JAR, resources, tests or runtime product.

The native workspace follows active DEFAULT/STRICT locking unless explicitly
overridden. Without active locking it selects without lock pins. Metadata
observations default to a generation derived from native lock and verification
bytes; an explicit `metadata_refresh` authorizes another generation. An empty
dependency configuration needs no verification file; any activating external
requirement still requires native artifact trust. Custom task actions,
annotation processors, modular sources, compiler argument providers, forked or
different compilers and custom source paths fail explicitly. Generated sources
must be modeled as graph actions instead. Non-UTF-8 source membership is
preserved, with interpretation left to the native compiler.
Native Java compilation rejects selected AARs instead of extracting their
nested classes. Explicit Android graphs retain their separate AAR support.
Kotlin and Android plugins, mixed supported/unsupported plugins, multiproject
builds and unsupported executed configuration report structured diagnostics
instead of returning partial Java graphs or falling back to Gradle. Kotlin DSL
support does not include Kotlin's general static name/type validation.
Script-derived lock publication remains unsupported.

[`gradle_dependencies`](/reference/prelude/gradle_dependencies) imports native
lock state or selects dependencies in Starlark from declared or acquired Maven
and Gradle metadata. Repository acquisition uses configuration-local deferred
rounds. Each final `gradle_classpath` provides `java_library` with ordered compile
and runtime JARs, so a consumer waits only for its settled configuration.
Metadata producers never publish provisional artifact choices. Resolver-owned
`gradle_metadata_response` targets acquire bounded, explicitly refreshed
observations; `maven_artifact` targets acquire checksum-pinned files.

Configuration requirements accept group/module/version records with
`constraint = true`. These constrain reachable direct and transitive modules
without introducing dependencies, metadata requests or classpath positions.
The marker is boolean; `false` retains ordinary dependency behavior.
Constraint records accept optional `reason`, but not attributes, exclusions
or catalog aliases. Native declarations export inherited ordinary external
constraints through the same records; project, forced and attributed
constraints fail explicitly. Constraint snapshots precede lock-policy
finalization and are checked again before export.

Supported AARs use deferred content discovery. Classpath providers forward
assets and native libraries through `transitive_asset_roots`,
`transitive_asset_files` and `transitive_android_native_libraries`. Java and
Kotlin intermediaries forward these payloads only through runtime-bearing
dependency roles. Resource processing, manifest merging and consumer rules
are unsupported rather than silently discarded.

Restricted native mode uses an uncached `gradle_declarations` producer to
evaluate declared source snapshots with Gradle 8.14.3 and Java 17. It obtains
requirements, repositories and consumer attributes without native dependency
selection. It rejects unsupported rules and file repositories outside the
project. Executable evaluation does not establish complete replay authority;
native-mode read-only affected queries fail closed. Explicit repository mode
can replay settled metadata without executing Gradle.

Native declaration output includes `dependency_locking`, mapping requested
configurations with active locking to `DEFAULT` or `STRICT`. These policies
require the standard `gradle.lockfile`, no ignored dependencies and no Struo
lockfile override. Struo's explicit `locked` policy requires complete state even
where native `DEFAULT` would permit missing state; `update` selects afresh
without native source writes. Lenient locking and custom native lock locations
are unsupported. Pending lock-policy providers fail without evaluation because
their results can depend on native configuration attribute realization order.
Active native locking requires fixed repository URLs (`String`, `URI` or `File`)
and rejects deferred or custom URL values for the same reason.

Direct declaration producers capture package-local `srcs` during analysis.
Their optional `java_home` and `gradle_home` default to `JAVA_HOME` and
`GRADLE_HOME`, or version-manager-resolved executables on `PATH`.
`project_dir` defaults to the owning package; resolver-generated producers
instead receive explicit homes, the original project directory and captured
`declaration_files` bytes. Staging binds the supplied bytes, not arbitrary
reads performed by executable build scripts. Native mode therefore rejects
`lock_proposal` until complete executable input provenance is available.

`gradle_lockfile_encode(previous, updates)` returns native lock text, preserving
untouched configurations. `previous` is existing lock text or `None`;
`updates` maps configuration names to settled coordinate lists, an empty list
for an empty configuration, or `None` for removal. The result is `None` when
no configurations remain. Conflicting versions fail before serialization.
`gradle_verification_metadata_encode(previous, additions)` preserves native
verification policy and adds reviewed SHA-256 pins by full coordinate and
artifact filename. It rejects conflicting existing checksums and never
enrolls downloaded hashes automatically.

`gradle_lock_update` stages these bytes with exact source preconditions for
explicit `struo edit sources` publication. Builds and cache restoration never
modify source locks. See the target-kind references for supported declarations,
repository policy, native evaluation restrictions and verification limits.

## JavaScript workspace builds

Plain pnpm workspaces are discovered from `pnpm-workspace.yaml` and member
`package.json` files. Struo exposes nonempty `build` and `test` scripts even
before installation. Running scripts requires Node.js, pnpm, and a supported
`pnpm-lock.yaml`, but does not require a checkout-local `node_modules`.
If `package.json` pins pnpm, that version must already be on `PATH`.
Same-script workspace dependencies run first, including through members that
do not define the script. A test does not implicitly run a build.

Declare build products in the workspace's `struo.toml`. Paths are relative to
the workspace root and keyed by package name. Use `test_builds` for tests that
read generated products. Use `build_deps` for ordering not implied by package
dependencies, such as a generated tool shared through the workspace root by
several sibling packages. `data` adds shared source globs.

```toml
[[target]]
name = "pnpm"
kind = "pnpm_workspace"

[target.attrs.build_outputs]
library = ["packages/library/dist"]

[target.attrs.test_builds]
app = ["library__build"]
```

Struo stages declared products for consumers and restores them from cache in
the target's output directory, not in the source checkout. Each `test` script
runs as one suite with cached normalized results and logs. Struo does not
guess product paths or fall back to uncached script execution. Turborepo, Nx,
and React Native Builder Bob keep ownership of their workspaces. The React
Native library resolver can represent a matching root Bob `prepare` script
as the separate library build rather than a dependency materialization hook.

An explicitly declared `javascript_dependencies` target takes precedence over
automatic pnpm discovery in the same directory. An explicit `pnpm_workspace`
can coexist with it and uses that target's dependency layouts.

`javascript_dependencies` is an experimental frozen-lock dependency reader.
Declare it next to the workspace's `package.json` and native lockfile:

```toml
[[target]]
name = "dependencies"
kind = "javascript_dependencies"
```

It reads pnpm lockfile version 9, npm lockfile versions 2/3, Yarn Classic,
Yarn Berry metadata versions 6/8/10, and Bun text lockfile versions 1/2.
Set `lockfile` when more than one lockfile is present. The resolver reads
workspace manifests without network access and emits `javascript_package`
fetch targets and `javascript_node_modules` layout targets. Use
`struo query targets` to find the generated IDs. The root layout is
`node_modules`; member layout IDs encode their directory, for example
`packages+a.node_modules` for `packages/a`.

Each package fetch verifies its native content pin through `download`.
pnpm layouts retain peer snapshots in an isolated virtual store; npm and Bun
retain lockfile install positions. Yarn uses a deterministic hoister rather
than reproducing every native hoisting choice. Berry requires
`nodeLinker: node-modules` or `pnpm` and a committed `.yarn/cache`:
its checksum authenticates Yarn's ZIP, not the registry tarball. Fetches
share immutable content across workspace members. Each member layout waits
only on its closure, including linked members and dependencies visible from
the workspace root. Building `dependencies` waits for every member instead.

The graph path writes relative `.bin` links, not checkout-specific pnpm
shims, and produces no native installer state files. Existing host-installed
test, lint, Nx and Turbo inputs omit volatile state inside `node_modules`,
including `.modules.yaml`, `.pnpm-workspace-state*.json`, `.vite` and `.cache`.
Host-created `.bin` shims are not rewritten by that filtering.

Frozen mode reports a stale lock with a structured native repair command;
update mode below proposes native lock bytes without mutating sources.
Git/local directory dependencies, patches, catalogs, implicit native
builds, private registry authentication, Bun binary locks, PnP, libc
selection, complex workspace globs and competing Berry peer providers are
not supported. Use the native installer when those features are required.
Workspace range checks support numeric versions, caret, tilde, comparators,
wildcards, hyphen ranges and alternatives; other linked ranges need the
native resolver. Full native peer resolution and resolution-configuration
freshness remain experimental limitations.

Frozen Yarn layouts require the default hoisting and self-reference policies.
Classic `workspaces.nohoist`, Berry `nmHoistingLimits` and `nmSelfReferences`,
and member `installConfig` settings report `javascript.yarn_layout` when they
request a nondefault layout. Explicit default settings remain supported.
Frozen Berry platform conditions support single `os` and `cpu` equalities
joined by `&`. Unknown, complex, malformed or repeated clauses report
`javascript.yarn_conditions` rather than selecting an approximate package set;
libc selection reports `javascript.libc`.

### JavaScript resolution callbacks

The experimental `javascript_resolve_pnpm(manifests, metadata, lock = None)`
helper performs a pure Starlark resolution round for pnpm v9. `manifests` maps
workspace-relative member directories to decoded `package.json` objects; the
empty key identifies the root. `metadata` maps registry package names to
decoded registry responses containing `versions` and `dist-tags`. `lock` is
the previous decoded native lock, when available. The helper does not fetch
metadata, run a package manager, or write source files.

It returns one of these records:

- `{"status": "metadata", "packages": [...]}` requests missing registry
  metadata, sorted by package name. It exposes no provisional lock or final
  consumer targets.
- `{"status": "conflict", "code": ..., "message": ...}` reports a
  selection conflict, unsupported policy or bounded-resolution limit.
- `{"status": "resolved", "lock": ..., "lockfile": ...}` supplies the
  selected native lock object and deterministic YAML bytes.

The restricted solver handles registry dependencies and npm aliases,
workspace links, distinct provided-peer contexts, optional reachability,
compatible prior pins and retained unknown lock fields. Required paths
upgrade optional-only snapshots. Existing integrity pins cannot silently
change when a registry response changes. Missing required peers, workspace
peer providers, nested contextual peer providers, multiple peer names with
aliased providers, conflicting prior child pins across contexts, overrides,
patches, catalogs, package extensions and
unsupported lock settings produce conflicts rather than guessed locks.
Optional platform packages remain recorded in the portable lock; the
selected member layout applies the host's platform rules.

`javascript_select_version(metadata, spec, locked = "")` supplies the
npm-range/pnpm-default selection policy used by that solver: a compatible
prior pin, then an eligible `latest` tag, then the highest satisfying
nondeprecated release when one exists. Explicit tags and pnpm's `*` latest
preference can select a prerelease; ordinary ranges retain npm's prerelease
exclusion rules. This is not a universal policy for every package manager.

`javascript_resolve_yarn_classic(manifests, metadata, lock = "", active_members = None)`
provides Yarn Classic's separate selection and native v1 writer. It retains
compatible descriptor pins and their child ranges, otherwise prefers an eligible
`latest`, then the highest satisfying version, including deprecated releases.
Ordinary `*` excludes prereleases. Workspace links use compatible native ranges.
`active_members` limits the roots whose closures must settle; matching local
workspaces reached transitively are included without resolving unrelated members.
The result requests missing metadata, reports a structured conflict, or returns
settled entries, selected metadata, reached members and native lock bytes.
Classic aliases with the same archive can retain distinct child dependency
instances. Their layouts share one fetch when the exact archive URL and
integrity agree. Different retained acquisition tuples have distinct fetch
targets, even for the same package version, so independently settled members
cannot publish conflicting target definitions.

`javascript_resolve_npm(manifests, metadata, lock = None, active_members = None, node_version = "")`
selects public registry dependencies and writes native package-lock v3 records.
It retains compatible native positions, archive pins, child ranges and unknown
fields. New choices stay nested below their requesting package or workspace,
so independent members cannot compete for a new global hoist position. Native
Node resolution is preserved; the result is not npm's maximally hoisted tree.
The helper returns metadata requests, a conflict, or `lock`, `lockfile` and
reached `members`. `node_version` is required when metadata contains Node
engine constraints. The graph adapter supplies the observed Node version.
Selection follows npm's tag, deprecation and engine preferences rather than
pnpm's or Yarn Classic's preferences. Derived `dev`, `optional` and
`devOptional` lock flags are omitted instead of retaining stale classifications;
native installation derives reachability from the recorded dependency edges.

`javascript_resolve_bun(manifests, metadata, lock = None, active_members = None, registries = None)`
selects public registry dependencies and writes native Bun text lock v1/v2
tuples. It preserves compatible archive tuples, install positions, workspace
declarations and unknown lock fields. New choices use nested Node positions;
the output is not Bun's maximally hoisted tree. `registries` maps the empty
scope and optional named scopes to registry URLs, so retained empty archive
URLs keep their native registry meaning. Bun's own tag/deprecation preference
is separate from npm's engine-aware selection. The result shape matches the
npm helper. Unsupported contextual peers, bundles, overrides, package extensions, catalogs,
patches, trusted lifecycle builds, dependency-class collisions and prerelease
ranges fail explicitly. Exact prereleases and tags are supported.

`javascript_resolve_berry(manifests, metadata, lock = None, active_members = None, registries = None)`
selects npm/workspace descriptors and retains compatible native locators,
checksums and unknown entry fields. Alias descriptors consult the remapped
descriptor's retained resolution. New ranges select the highest compatible
nondeprecated release, rather than Classic's `latest` preference. The helper
returns metadata requests, a conflict, or settled `entries`, `archives` and
reached `members`. A separate per-locator action verifies the registry SRI
and uses Yarn 4.19.0 only to encode the native ZIP and checksum. Deferred
finalization validates retained checksums, groups descriptors by locator and
writes native metadata-version-10 locks. Peers, platform conditions,
extensions and installation overrides fail explicitly.

The experimental deferred-graph integration connects these helpers to
`javascript_dependencies` with `resolution = "update"`. Set `lockfile` to
`"pnpm-lock.yaml"`, `"package-lock.json"`, `"bun.lock"` or `"yarn.lock"` when no lock exists and supply a nonempty
`metadata_generation`. Each generation identifies an authorized registry
refresh: reusing it permits cache replay of the same observations, while a
new value requests fresh metadata. Registry URLs and the generation are
keyed; this is not an automatic TTL or conditional HTTP refresh policy.

`javascript_registry_metadata` acquires one registry response through
`fetch_response`, with a 16 MiB bound, an explicit refresh identity and a
public-registry trust identity. Local caches and shared filesystem object
stores support the required atomic conditional creation. HTTP and Tuist
cache providers currently reject registry observations rather than weakening
their authority. `javascript_runtime_metadata` supplies npm's selected Node
version through a cacheable, network-denied action. Neither target runs a
package-manager resolver.
Exported `javascript_resolve_registry_round` callbacks read only declared
producer outputs, select versions and contexts in Starlark, and request
further metadata until each member's relevant closure is settled. A member
layout retains its metadata provenance through an explicit `resolution`
dependency role. It does not depend on unrelated members' resolution.

`javascript_lockfile` writes the proposed native lock only under build
outputs. `js.lockfile` merges the settled member locks deterministically;
conflicting shared entries fail instead of selecting the first completed
branch. An unchanged lock retains its original bytes, including comments.
The merged target also emits `source-proposal.json` with the observed source
SHA256 or explicit absence, output-relative native lock path and proposed
raw-byte BLAKE3 digest. Resolver-generated proposals also carry exact raw-byte
manifest/configuration preimages, observed optional-file absence and shallow
directory membership used for workspace discovery. `source_guards` carries
these records through generated lock targets. A directly declared lock target emits this proposal
when `source` names a package-relative destination; `source_digest` supplies
its observed SHA256, with an empty string meaning absent. Ordinary builds
and cache restoration never write source locks. Apply authorized updates
with `struo edit sources --file PROPOSAL --outputs OUTPUT_ROOT`; `--check`
validates without mutation. Settled read-only queries and affected-test
selection replay recorded graph evidence without executing metadata actions.
Missing or stale evidence returns an incomplete-graph diagnostic instead of
partial test selections.

Update mode currently supports the restricted pnpm v9, npm v3 and Bun text policies above,
and Yarn Classic registry dependencies. pnpm updates reject hook files and configured
hook paths, disabled `autoInstallPeers`, enabled `linkWorkspacePackages` or
`preferWorkspacePackages`, and other unsupported peer/link settings. The checks
cover workspace YAML and `.npmrc`; retained locks with nondefault peer settings
also fail explicitly. INI sections and environment-expanded configuration keys
are unsupported. Hook-file absence is guarded when publishing a proposed lock.
npm rejects peer placement, overrides,
`acceptDependencies`, `devEngines`, bundled packages and unsupported `.npmrc`
options. It does not convert version 2 locks during updates. Optional platform
failure removes the optional package's required ancestor chain; a required
root or workspace edge to that chain still fails. Classic updates reject peers, `resolutions`, flat
mode, `nohoist`, `installConfig`, Yarn configuration overrides, nonregistry sources
and lifecycle builds, including the root `prepublish` hook. Retained pins whose
metadata is unavailable fail explicitly rather than silently upgrade. Unknown
scalar fields and one-level extension maps are retained; deeper lock extensions
fail instead of being discarded. Its `.npmrc` accepts only public registry mappings. Platform
filtering uses selected registry metadata because v1 locks omit OS/CPU conditions.
Berry updates require `packageManager: "yarn@4.19.0"`, `berry_yarn` pointing to
that CLI's JavaScript file, a `node-modules` or `pnpm` linker and compression
level 0. Frozen mode also reads Berry metadata versions 6 and 8 from committed
native ZIP caches. No native resolver serves as an update-mode fallback.

`javascript_build` consumes exactly one `javascript_dependency_set`. Its
provider supplies `javascript_root`, the installation tree, and
`javascript_source_root`, its original workspace-relative package directory
(empty for the workspace root). Source overlays retain their paths relative to
that installation root, including when the consumer lives in another package.
`react_native_dependencies` and generated `javascript_node_modules` targets
provide graph-owned locked dependency layouts. React Native providers select
one `member` directory and carry declared workspace source overlays in
`javascript_sources`. Generated layouts also expose the manifests required by
their workspace closure through `javascript_sources`; `_workspace_manifests`
is the corresponding resolver-owned attribute. pnpm layouts additionally expose
validated regular root `pnpm-workspace.yaml` and credential-free `.npmrc` files
when present. Consumers stage these as declared inputs and the native script
runner retains configuration precedence.

Struo refuses malformed nonempty active registry and proxy URL settings before
staging, even when a native package manager retains the raw configuration value.
This staging-safety restriction applies to ordinary and scoped registry mappings
in root pnpm configuration and to Yarn's recognized registry and proxy URL
fields. It does not treat opaque catalog values as URLs or rewrite policy bytes.
Comments do not require valid URL syntax. Credential checks in comments are
best effort, without a guarantee against arbitrary or escaped secrets. Do not
put secrets in policy files, including comments.

`_yarn_launcher` carries a
validated relative native `yarnPath`. Its portable path and content identity
become `javascript_tools.staged_launcher` and `identity`, and each consumer
copies the launcher into its own stage. Acquisition does not execute it;
consumers use Node for its version probe and package-script invocation.
Generated `javascript_package_build` targets retain
immutable fetches and run approved dependency hooks in isolated dependency
contexts after descendant builds complete. Cycles share one stable-order
component. Each target exports `javascript_built_packages`, a map from logical
package-context keys to generated package roots. Layout and build targets
consume that map through the `builds` dependency role; their resolver-owned
`_plan` identifies both the immutable package and the built context producer.
Fetched package providers request materialization before dependent analysis so
tracked manifests determine whether approved hooks need confined execution.
Only that path uses private scratch and read-only-workspace enforcement;
ordinary materialization independently rejects unexpected approved hooks.
Ordinary materialization is cacheable by declared package contents, dependency
outputs, generated scripts and configuration, environment and toolchain identity.
Actual hooks remain uncached; a cached dependent layout cannot skip them.
Confined uncached commands publish a regular archive, then bounded extraction
validates the package trees and contained links. Missing confinement fails
closed instead of running dependency code without it.
Berry layout plans also carry `Y` records mapping native locators to relative
installed locations. The linker writes these as a sorted native
`node_modules/.yarn-state.yml` map for package binary discovery, without
volatile timestamps or absolute checkout paths. Both supported Berry layouts
use the node-modules execution linker; consumers supply their native lock and
credential-free configuration as source overlays.
`_own` carries component package paths and authorization, `_unknown_policy`
rejects unmodeled native trust defaults, and `_excluded_members` excludes
unrelated workspace source trees from hook inputs. All action inputs include
the selected workspace source contents. Final layouts include generated files
without modifying acquired packages or waiting on unrelated members.
Lifecycle execution is uncached because arbitrary scripts can invoke host tools
outside the declared Node and shell identities. Content-keyed final layouts do
not authorize skipping a required lifecycle execution.
For pinned pnpm 10.34.9, Boolean workspace `ignoreScripts` and `ignoreDepScripts` settings
override their corresponding `.npmrc` values independently; either effective
setting suppresses dependency hooks. Other versions reject these workspace
settings rather than applying unverified precedence.
An explicit pnpm `neverBuiltDependencies` list permits builds except for its
listed packages, including an empty list that permits all. Null or absent values
retain the manager's default authorization; suppression remains authoritative.
Workspace denylists require the verified `pnpm@10.34.9` pin. Root
`package.json#pnpm.neverBuiltDependencies` remains supported separately,
including for pnpm 10.0.0, which does not read the workspace policy.
See [dependency lifecycle builds](/reference/prelude/javascript_dependencies/#dependency-lifecycle-builds)
for supported authorization settings, relocation constraints and native
toolchain limits. Root/workspace hooks and implicit node-gyp builds still
reject explicitly. Workspace declaration failures use `javascript.lifecycle_scripts`
or `javascript.implicit_node_gyp`; dependency components preflight automatic
native builds before any own hook and include structured repair details in
the action failure. npm's `gypfile: false` disables its implicit detection,
without assuming the same behavior for other managers.
The current representation caps aggregate component
materialization plans at 100,000 entries per dependency owner.
Depend on the selected member layout, not the full dependency owner, to
allow unrelated package fetches to overlap the build.
Only `react_native_dependencies` provides React Native and Hermes identities.
Dependency layouts supply `javascript_tools` with a package manager's `name`,
resolved `executable` and versioned `identity`.
`javascript_tools.ignore_workspace` makes standalone pnpm consumers skip
ancestor workspace discovery in version probes and package commands. Generated
pnpm layouts set it when the installation root has no `pnpm-workspace.yaml`.
When nonempty, `javascript_tools.staged_launcher` names the executable relative
to the installation tree. Consumers resolve it from their own copy of that
tree. The `version` field selects version-specific invocation and install-state
handling.

The build copies the complete installation and overlays `srcs` and optional `data` before invoking
the package manager with `run`, the required `script`, and optional `args`.
`package_dir` defaults to `.`. Required `outputs` are workspace-relative build
products, exposed as `products`; they must not name the workspace root or
escape it. If `export_products` is set, builds that share the same installation
can depend on the build to stage its products at the same relative paths.
`srcs_exclude` prunes source and data overlays; `ignore_source_symlinks`
keeps those overlays from copying symbolic link targets. `env` declares
non-secret environment values and `node` selects
Node.js. Sources, installed dependencies, arguments, environment, Node.js
version, and package-manager identity participate in the action cache key.
The provider's installation remains immutable while scripts run in private
staging directories. See [React Native](/guide/graph/react-native) for library
and Expo boundaries.
For graph-generated layouts, include the linked workspace manifests and
sources in `srcs`. The provider's `javascript_workspace_bins` lists bin files
made executable in that private staging directory; original source modes
remain unchanged. Resolver-owned `_affected_srcs` paths retain native
manifest/configuration ownership without adding the whole lockfile to each
fetch key. Lockfile changes conservatively select all member test closures;
member manifest changes select their reverse dependency closures.

The React Native library resolver uses Jest's native discovery for its suite
instead of passing declared paths as an allowlist. Its declared inputs still
control cache invalidation and affected selection, even before Jest is installed.

## Loading Project Modules

Project modules are listed from the root manifest:

```toml
[modules]
paths = ["modules/*.star"]
```

When the workspace root is a `struo.star`, a `.star` file that a package's
`struo.star` loads, directly or through other loaded files, is also a project
module when it exports a target kind, so it needs no `[modules]` entry. Files
that only define macros are evaluated where they are loaded and are not
project modules.

Each matched file exports one or more public target kind symbols. Public
symbols are module globals that do not start with `_`. The exported
symbol name becomes the target kind unless the target kind explicitly sets
`kind`.

```python
def _copy_impl(ctx):
    out = declare_output("copied.txt")
    srcs = glob(ctx["srcs"])
    copy_path(
        srcs[0],
        out,
        inputs = srcs,
        identifier = ctx["label"]["id"] + ":copy",
    )
    return {
        "label_id": ctx["label"]["id"],
        "copied_file": out,
    }

copy_generated = target_kind(
    docs = "Copy one declared source file into the target output directory.",
    attrs = [],
    providers = ["copied_file"],
    verbs = [verb("build", ["default"])],
    impl = _copy_impl,
)
```

Module globals are immutable once a module has loaded. A resolver or
implementation that assigns into a module-level list or dictionary fails with
`Immutable`. Keep state in local values and call the host globals again when a
callback needs an answer twice: they answer a repeated question from memory.

## Target Kind Schema

`target_kind(...)` declares the public contract exposed by `struo query schema`
and by [Model Context Protocol](https://modelcontextprotocol.io/) target kind
discovery.

- `kind`: optional override for the target kind used in `struo.toml`.
  When omitted, Struo uses the exported symbol name.
- `docs`: short human-readable target kind description.
- `attrs`: `attr(...)` declarations. Supported types include `string`,
  `bool`, `int`, `float`, `list<string>`, `map<string, string>`,
  `target`, `any`, and nested values used by `select`. Use `any` for
  contract-owned structured data, including nested `map<string, any>` values;
  the contract owner must validate its semantics.
- `deps`: `dep(...)` declarations that name expected providers. An explicitly
  declared role with an empty provider list accepts any existing target.
  Omitting the role does not grant that permission.
- `providers`: provider names this target kind can return.
- `resolver_metadata_only`: `False` by default. Set `True` for a resolver that
  only returns `attrs`. Struo supplies an empty `ctx["files"]` without reading
  `srcs` or `resolver_inputs`. The callback cannot add targets, edges or deferred
  work and does not claim nested native projects. Such kinds may appear as
  concrete deferred or fallback outputs; their producer must supply the resolved
  attributes because those outputs do not run load-time callbacks. `rule(...)`
  accepts the same option.
- `lock`: `None` by default. Set the ecosystem's directory name, such as
  `"crates"`, when the resolver can pin its project's dependencies. `struo lock`
  then calls the resolver with a request, and the resolver returns or promises
  one `lock_proposal` target as a root. Struo writes that target's `files` to
  `struo.lock/<ecosystem>/<package>/` and removes files it no longer lists.
  `rule(...)` accepts the same option.

  `struo_lock_request(ctx)` returns `None` while building. During `struo lock`
  it returns `update`, the packages to move as `name` or `name@version`, with
  `"*"` for all of them, and `refresh`, an identity that makes registry
  observations new. `struo_lock_read(ctx, ecosystem)` returns the tables of
  every pinned package by package name, or `None` without pins.
  `struo_lock_files(entries)` turns a list of `(package, table, fields)` into
  file contents by file name. Name a table by its version, or `member` for a
  package of the workspace itself. The fields are `source` and `sha256`, which
  are strings, and `uses`, a list of strings. While building, a resolver must
  use only these pins and call `struo_lock_stale(ctx, ecosystem, message)` when
  they do not satisfy the manifests.
- `accepts_ready_dependencies`: `False` by default. Set `True` only when
  analysis uses dependency providers as descriptions, without reading their
  generated files or probing whether those files exist. Struo may analyze
  this target before a dependency finishes. Every generated file consumed by
  an action, including deferred expansion, must be declared in its `inputs`.
  Struo waits for those specific outputs before hashing or executing the action.
  Other target kinds retain the complete-dependency analysis barrier. `rule(...)`
  accepts the same option.
  With workspace-local execution state enabled, stable regular-file outputs of
  successful local commands may become available before cache capture finishes.
  Struo validates inputs before releasing readers, retains output ownership and
  its resource reservation through capture, and checks the captured digests and
  inputs again before publishing a reusable result. Stable directory outputs and
  cache hits become available after their action finishes; cached paths are
  restored before use rather than assumed to be materialized. Outputs that
  another action in the target may rewrite retain the completion barrier, as
  do targets with deferred action expansion.
- `action_completion_outputs`: optional provider field listing declared output
  paths that consumers may use as soon as their producing action completes,
  without waiting for sibling actions in the same target. Consumers must opt in
  with `accepts_ready_dependencies` and declare each generated input. Only
  non-intermediate command and file-write actions qualify. Paths overlapping
  another action's outputs, argument files, writes or cleanup retain the target
  completion barrier. Deferred action expansion excludes this optimization.
  Cache hits restore outputs before releasing consumers; a later producer
  failure still fails the build. This field does not change action identity.
- `verbs`: `verb(...)` declarations for the command surfaces this target
  kind supports, such as `build`, `lint`, `run`, `test`, or `metadata`.
  Modules written before the rename keep working: `capabilities`,
  `capability(...)`, `enables_capability`, `default_capability`, and
  `ctx["capability"]` mean the same as their `verb` forms.
- `tools`: `tool(...)` declarations for workspace tools the implementation
  needs during analysis or execution.
- `examples`: `example(...)` declarations for starter workspaces exposed
  to agents.
- `source_references`: `source_reference(...)` declarations that connect this
  target kind to authoritative external rules, plugins, registry records, or
  build-system concepts.
- `impl`: optional function that declares actions and returns a provider
  record.
- `resolver`: optional function that reads declared text inputs and returns
  synthetic targets before graph validation and scheduling.

Attributes can be configurable unless their schema sets
`configurable = False`. Non-configurable attributes reject `select` and
`concat` during validation before the implementation runs. A configurable
attribute arrives in `ctx["attr"]` unresolved, as `{"select": {...}}` or as
`{"concat": [...]}`, whose parts are lists and selects of lists to join.
`_configured_attr(ctx, name, default)` resolves both for the target's
configuration.
Set `implemented = False` on compatibility attributes that should remain
discoverable but are not available yet. Validation returns
`unimplemented_attr` with an attribute-scoped repair before analysis starts.
Values declared with the `target` type use the same package-relative target
syntax as dependency references. Complete-workspace validation confirms that
each referenced target exists and returns an attribute-scoped repair when it
does not.
Use `package_relative_path` for a literal slash-separated path inside the
package. Validation rejects absolute paths and `.` or `..` segments without
checking whether the file exists.
Use `allowed_values = ["first", "second"]` on a `string` or `target` attribute
when the schema accepts a fixed set. Validation reports an attribute-scoped
repair before analysis when a manifest supplies another value.
Use `disallowed_values = ["", "reserved"]` when the schema accepts arbitrary
strings except for a small reserved set. Validation ignores surrounding
whitespace when comparing these values and reports an attribute-scoped repair
before analysis.
Use `required_unless = "cmd_bash"` on `cmd` to require at least one of
the two attributes. Both may be present. The target kind chooses which to use.

A non-configurable `bool` attribute can turn on a verb or provider.
For example, `genrule` declares `run` and `struo_executable` on the kind,
then sets `enables_verb = "run"` and `enables_provider = "struo_executable"`
on `executable`. The schema lists both, but the graph exposes them only for
targets where `executable` is true. An omitted attribute uses its default,
or false if it has no default.

Use `min_count` and `max_count` on `dep(...)` when a dependency role requires
a bounded number of targets. For example,
`dep("deps", ["application"], min_count = 1, max_count = 1)` requires exactly
one default dependency and reports an attribute-scoped repair before analysis.
Set `waits = False` on `dep(...)` for a role whose targets must finish before
the build succeeds but that the target itself does not read, such as a
completion gate. The target then starts as soon as its other dependencies are
ready, and its analysis receives no providers, outputs or action digests from
that role. The build still schedules those dependencies and reports success
only after they complete.
Set `attribute = True` on `dep(...)` when the role is written as the attribute
of the same name, as `genrule` does with `tools`. Each entry of that attribute
names a target and becomes a dependency in the role; the attribute keeps its
value. Set `forwards = True` on a role whose targets this target stands for,
as `alias` does with `actual` and `test_suite` with `tests`. Selecting the
target on the command line selects those targets, and depending on it depends
on them. Forwarding cycles fail graph loading.
Set `inherits = True` on a role whose targets' dependencies this target also
needs, as `rust_test` does with `crate`. When the graph loads, the target gains
the dependencies of each target in that role, in every role its own kind
declares, placed before its own entries and without duplicates. Roles the
target's kind does not declare are skipped, as are the target itself and the
targets in the inheriting role. Inheritance goes one level deep. The inherited
edges are ordinary dependencies: graph queries list them, affected-test
selection follows them, and visibility is checked from the inheriting target's
package.
Set `host = True` on a role whose targets run during the build, as `genrule`
does with `tools`. When the configured platform differs from the host, the
role's targets and their dependencies build for the host's operating system
and architecture, without the platform's tokens but with its flags and
`--config token=` values. A target in that closure that a resolver generated,
or that does not load for the host, keeps the configured platform.
Set `default_verb = "<verb>"` on an attribute role to fill it,
when the attribute is empty, with every other target of the same package
whose kind has that verb, except targets whose `labels` include
`manual`. Set `label_filter = "<attribute>"` to filter the role by an
attribute of the same kind that lists labels: a target stays when its
`labels` hold every plain or `+` entry and none of the `-` entries. If the
target kind declares a string attribute named `size`, its value or the
declared default counts as an extra label for this filter. Targets
whose kind forwards, such as a nested `test_suite`, stay as they are.
`test_suite` declares both on `tests`, with `test` and `tags`. Graph loading
applies them before forwarding, so command-line selection and dependents see
the filtered targets.

## Generated Sources

A target kind that produces files for its dependents lists `files` in
`providers` and returns a `files` key: the workspace-relative paths of those
files, in order. `genrule` returns its `outs`, and `filegroup` returns the
files its `srcs` match plus the files of the targets it names.

A kind accepts targets in `srcs` by declaring a `srcs` dependency role that
requires `files`:

```python
deps = [dep("srcs", ["files"], "Targets whose files are compiled as sources.")]
```

When the graph loads, an entry of `srcs` without glob syntax (`*`, `?`, `[`)
that names a target in the graph, such as `./gen`, `../tools/gen`, or
`tools/gen`, becomes a dependency in the `srcs` role and leaves `srcs`.
Selects and concats resolve first, so a branch can name a target. Visibility,
`struo query target`, query expressions, and affected-test selection follow
the edge like any other role, and `struo edit` keeps the entry as written.

During analysis the `files` of every `srcs` dependency are appended to
`ctx["srcs"]`, and `glob()` returns each of them unchanged even though it does
not exist until the dependency builds. A kind that expands `ctx["srcs"]` with
`glob()` and passes the results to actions as declared inputs therefore
receives generated sources with no other change. Scheduling builds the
dependency first, and a change to its inputs changes the consumer's action
inputs. `glob()` does not match generated files by pattern. The `srcs`
dependency providers are also in `ctx["deps_by_role"]["srcs"]`.

A `files` provider may also return `source_tree_paths`, which maps each
generated file to the workspace path it stands for in the source tree.
`genrule` maps each output to its `outs` entry in the genrule's package, and
`filegroup` passes on the paths of the targets it names. A kind whose compiler
finds files relative to each other, such as Rust modules next to the crate
root, copies its sources under one root at these paths. The Rust kinds do this
whenever `srcs` names a target, so `crate_root` can name a generated file and
a checked-in crate root can declare a generated module.

Validation reports:

- `ambiguous_source` when an entry names both a target and an existing file,
  with repairs that spell each choice.
- `unsupported_source_target` on the target, failing its build, when its kind
  declares no `srcs` role, with the kinds that do.
- `incompatible_dependency_provider` when a named target does not provide
  `files`, with the kinds that do.
- `missing_source` for a literal entry that matches neither a file nor a
  target, with nearby target names.

## Native Project Discovery Contract

`native_project(...)` lets a module recognize an ecosystem-native integration and
map it to one ordinary seed target. The seed target's resolver emits the
detailed graph through the same typed resolver contract as
manifest-authored targets.

```python
native = native_project(
    name = "native",
    target_kind = "native_workspace",
    target_name = "native",
    docs = "Recognizes a native integration.",
    markers = ["project.native"],
    inputs = ["project.lock", "config/**/*"],
    exclude = ["build"],
    input_exclude = ["build", ".git"],
    manifests = ["project.native", "project.lock", "**/module.native"],
    on_match = "stop",
    max_depth = 16,
    requires_tools = ["native-tool"],
)
```

- `target_kind` names the target kind instantiated by the seed. Schema loading
  rejects a native integration that references an unknown target kind.
- `markers` lists files that must all exist in one directory. The first entry
  drives the bounded scan. A path segment may hold one `*`, such as
  `*.native` or `project.*`, which matches at least one character.
- `marker_exclude` lists file name patterns, in the same one-`*` form, that the
  first marker never matches, such as `*.bak` copies beside `project.*` files.
- `primary_json_pointer` optionally requires an RFC 6901 pointer beginning
  with `/` to resolve to a non-null value in a single-segment primary marker.
  Only regular JSON files up to 1 MiB are read for this check.
- `inputs` adds optional text globs to the seed's resolver inputs. Markers are
  always included.
- `target_name` names the ephemeral seed target. When the first marker is a
  single file name with a `*` and `on_match` is `"descend"`, one `*` in
  `target_name` stands for the text the marker's `*` matched, and each matching
  file seeds its own target: `target_name = "*_app"` with
  `markers = ["project.*"]` seeds `web_app` for `project.web`.
- `exclude` lists directory names skipped during discovery.
- `input_exclude` lists directory names that cannot hold a resolver input, so
  gathering the seed's inputs does not descend into them. This is a different
  question from `exclude`: a vendored dependency directory is excluded from
  discovery, because it is not a project of its own, and yet its manifest is an
  input to the project that vendored it. A build output tree or a version
  control directory is neither, and walking one to look for inputs is the
  largest avoidable cost of loading a large workspace.
- `manifests` lists package-relative globs for files that describe the
  project's structure rather than its implementation, such as package
  manifests, lockfiles, and build settings. It defaults to `markers`.
  `struo query graph-repro` copies these files when it exports a redacted
  reproduction and writes every other file in the project as an empty
  placeholder, skipping the directories `input_exclude` names, so name every file the resolver needs the contents of to
  derive the same graph, and nothing that holds implementation code or
  secrets.
- `export_roots` lists literal package-relative directories to include in a
  graph reproduction even when an ancestor is pruned by `input_exclude`.
  It defaults to `[]`. Use narrow roots for generated graph metadata or
  dependency sources inside an otherwise disposable cache. The same
  `manifests` patterns determine which files retain their contents; other
  files become empty placeholders. Nested `input_exclude` directories remain
  pruned, symbolic links are not followed, and the export's file limit still
  applies. This does not change native discovery or resolver input gathering.
- `export_workspace = True` anchors the graph reproduction walk and its
  `manifests` and `export_roots` at the workspace instead of the package. Use
  it when a nested project can read build definitions outside its directory.
  The reproduction includes discovered marker files and empty directories.
- `export_manifest_filter` optionally names a module function taking the
  workspace-relative manifest path, source text, list of exported marker
  paths, and `None` on its first pass over regular files. Returning `None`
  defers a file to a second pass, which also handles in-workspace links and
  receives a dictionary of manifest paths and already filtered text. If a link
  points outside the workspace, its source is `None` and is not read.
  Returning `None` on that pass leaves an empty placeholder or omits the link.
  On Unix, a final call passes a list of symbolic link paths in place of the
  manifest path, with source `None` and the same markers and manifest dictionary.
  Return a subset of those paths to reproduce link-specific diagnostics using
  synthetic relative links instead of disclosing their original destinations.
  Use the filter to retain only graph inputs
  from manifests that may also contain credentials or unrelated configuration.
- `export_filtered_manifests` optionally lists package-relative globs of the
  manifests that `export_manifest_filter` rewrites. It defaults to `[]`, which
  passes every manifest through the filter. Other manifests are copied
  unchanged. Use it when only some manifests, such as source files reduced to
  the declarations a resolver reads, need rewriting.
- `on_match = "stop"` keeps the shallowest matching root, which suits native
  workspaces that own nested package manifests. `"descend"` recognizes every
  nested file marker. `"all"` recognizes every matching directory, including
  directory-spanning markers such as `*.xcodeproj/project.pbxproj`.
- `max_depth` bounds discovery.
- `requires_tools` reports executables needed when the seed resolver runs.
- `workspace_markers` optionally lists literal paths, such as `.git`, that
  identify a containing workspace. For configuration-free `build` and `test`
  invocations in a matching native project, Struo uses the nearest ancestor
  containing one of these paths as the filesystem boundary. Only that native
  project family beneath the invocation directory supplies seeds, so unrelated
  native integrations elsewhere in the repository do not block the command.
  Run, lint, and `--all` use the same boundary. Selection requires a marker
  directly in the selected project directory. A child project cannot change a
  repository-root invocation without an explicit target. Package-relative native
  targets select their owning project; sibling native seeds remain selectable.
  Marker files and directories both count. Without a containing marker, the
  invocation directory remains the boundary. Existing `struo.toml` manifests
  take priority. The default is `[]`, preserving ordinary workspace discovery.
- `claimed_by` lists target kinds that already describe the project. A target
  of one of these kinds whose sources or resolver inputs cover the first marker
  suppresses the discovered seed. Source coverage subtracts the target's
  `exclude_srcs` patterns; an explicit `resolver_inputs` match still claims the
  marker independently. A native seed in the same package can make
  this claim regardless of discovery order. Only seeds that survive selection
  claim other seeds, and cyclic claims are rejected. Authored targets whose kind
  has a resolver claim covered markers without being listed.
- `package_claimed_by` lists authored target kinds that own a project in their
  exact package without requiring their sources or resolver inputs to cover its
  marker. This suppresses that package's discovered seed only. Parent, child,
  and sibling packages are unaffected. The default is `[]`.
- `owns_descendants = true` makes a matched workspace root take precedence over
  other native project seeds beside or below it. Use this for a native
  workspace whose checked tree intentionally contains another package format,
  examples, or third-party projects that belong to the outer build.
- `owned_descendant_dirs` lists package-relative directories owned by a native
  project match. Other native project roots in those directories do not
  produce independent seeds. Matches at the same project root are unchanged,
  files remain available as inputs, and authored Struo targets still load.
  The default is `[]`.
- `enclosing_on_demand = true` lets a command run inside a nested project of
  this family reach the enclosing projects of the same family. The command
  still loads and selects only the nested project, and an enclosing or sibling
  project joins the graph only when a loaded target depends on one of its
  generated targets. A project loaded this way adds no default tests. Use it
  when nested projects build against targets their enclosing project owns,
  such as a shared set of locked dependencies. The default is `false`.

### Choosing an entry point

A seed's package can hold several native entry points, such as a workspace file
beside the projects it groups, or demo and tool projects beside the main one. A
resolver picks the one to load with `native_entry_point` when its owner leaves
the entry attribute unset:

```python
def _native_workspace_resolver(ctx):
    entry = ctx["attr"].get("entry") or native_entry_point(
        ctx,
        "native_workspace",
        "entry",
        [
            "*.suite/suite.manifest",
            ["*.proj/build.manifest", "*.proj/build.v2.manifest"],
        ],
    )
    if not entry:
        fail(ctx["label"]["id"] + ": no native entry point found")
    ...
```

`native_entry_point(ctx, kind, attribute, preferences)` checks `preferences` in
order. Each item is a package-relative pattern, or a list of equally preferred
patterns, matched only at the package's top level. The first item that matches
returns the workspace-relative path of the top-level file or directory it
matched; it returns `None` when nothing matches. When that item matches several
entry points, the seed reports a `native_entry_point_ambiguous` diagnostic for
`attribute` instead of loading. It carries one repair per candidate holding the
exact `struo.toml` target, of kind `kind`, that selects it. Other seeds in the
workspace still load.

Detection reads file names only. It does not evaluate executable manifests or
invoke native tools. Loading the graph runs the seed target's resolver through
the normal trusted analysis boundary.

Discovery retains at most 16 mebibytes of match records. Struo stops with an
error if a workspace produces more, rather than allowing repository size to
drive unbounded memory growth. Narrow the workspace include or exclude patterns,
or use `on_match = "stop"` when nested projects belong to one workspace.

Native discovery provides ephemeral seeds in workspace roots that have no explicit Struo
targets. Explicit targets take precedence only in their own package, so an
unrelated root target does not hide native roots elsewhere in a monorepo.
The configured workspace include and exclude patterns still define the
boundary.

Inspect the automatically derived graph through the ordinary query surface:

```sh
struo query workspace
struo query targets
```

Discovery never writes `struo.toml`. Resolver-emitted dependency and product
targets remain derived from the native manifest and lockfile. Model Context
Protocol callers use `struo_query_workspace` and `struo_query_targets`.

## Generated Zig Modules

Zig modules generated by host tools use `zig_generated_library`. Its single
`generator` dependency supplies the `struo_executable` path and runtime files;
`srcs` declares generator inputs, and `args` substitutes `{output}` with the
declared module path. Generation is a cacheable direct invocation. The emitted
`zig_module` carries that output as a source input and preserves ordinary
module dependencies from `deps`, including imports and transitive contexts.
Generators must be deterministic and declare every input they read.

Zig binary and compiled-library kinds accept `emit_docs = false` to omit the
documentation action and its output. The default remains `true`. Test targets
never generate documentation. Zig documentation source archives preserve source
modification times, so generated-source documentation is not byte-reproducible
across fresh runs; omit documentation when checking binary reproducibility.

### Zig package discovery

`zig_dependencies` reads pinned `build.zig.zon` entries in Starlark. Its default
`vendor_dir` is `zig-pkg`; another directory selects the static vendor reader.
`packages` selects direct aliases, including lazy ones, and defaults to eager
direct dependencies. Each pinned source has a `zig_package_source` acquisition
target. A deferred callback reads its verified manifest/build files and emits
module targets, explicit source-producer edges and further requests.

The acquisition action runs native `zig fetch` for exactly one specified source
in an isolated project. Its declared output is `fetch/zig-pkg/<hash>`, and the
action must produce that exact native hash before cache publication. Existing
native trees are acquisition inputs, not proof of verification. Builds and cache
restoration never rewrite the source manifest or workspace package store.
Acquisition uses `copied-inputs` sandboxing so staging symlinks cannot change
native tree hashing; workspace native-store hints use workspace-relative inputs.
The compiler's file digest supplies acquisition identity without a host command,
allowing settled definitions to participate in read-only graph replay.

Generated `zig_package` targets expose complete producer-enumerated sources
through `_source_files` and their dependency-free `metadata` verb. They
declare package-relative `_affected_srcs` ownership separately, without making
generated files graph-loading inputs. Settled affected-test queries retain this
ownership even when fetched outputs have been removed, without restoring them.
`_verified_identity` carries the verified hash, or that hash plus a normalized
contained path, separately from physical source paths and producer readiness.
Unverified manual vendor trees retain physical compiler-module identity.
`_module_names` preserves public module selection for lazy alias promotion.
Acquisition identities include source URL and Zig tool identity; mirrors remain
separate acquisitions but equivalent verified module contexts share Zig types.

Independent build consumers must depend on separate selected package closures
to avoid waiting for an aggregate containing every direct dependency.
Each set settles its eager metadata before publishing module edges. Lazy aliases,
including transitive aliases, become available only when that closure already
requires the same package identity. Their unused URLs are not acquired or
validated as new sources. Generated graph targets belong to their dependency set;
equivalent verified compiler modules still share content identity.
Read-only queries and affected-test selection require valid settled graph
evidence, as described in the deferred discovery contract below.

### Zig manifest encoding

The Zig prelude provides `zig_update_manifest(source, edits)` to produce proposed
`build.zig.zon` text without reading or writing files. `edits` maps dependency
aliases to field patches, or to `None` to remove an alias. A patch accepts
`url`, `hash`, `path` and `lazy`; `None` removes an optional field. New URL
dependencies require a nonempty URL and native hash. The caller must acquire
and verify the selected source before supplying its hash; this function does
not resolve URLs or verify content.

Setting `path` removes the old URL and hash. Setting `url` removes the old path.
An omitted `lazy` flag is preserved. Updating an existing URL entry can insert
its missing hash, including the case Zig 0.16's `fetch --save` leaves hashless.
Existing aliases, comments, unknown fields, line endings and unrelated text are
preserved. Added aliases are quoted Zig identifiers and sorted deterministically.

This is an encoding helper for built-in Zig resolver/update code, not a source
update command or a helper imported into custom project modules. Its returned
text must become a declared proposal output. A source transaction must separately
check the prior digest of the exact original bytes before applying it. Builds
and cache restoration must never apply the proposal implicitly.

[`zig_dependency_update`](/reference/prelude/zig_dependency_update) selects aliases
and schedules one uncached `zig_package_probe` per source URL. Each probe runs
native `zig fetch --save=source` for that source only and emits a scratch native
manifest containing its URL and hash, including resolved Git commit URLs. A
deferred callback reads the receipts, verifies explicitly requested hashes,
applies the native field patches and publishes a `zig_manifest_proposal`.
The final target exposes `proposed.zon` and `transaction.json`; source publication
remains a separate explicit operation through `struo edit sources`.

Transaction `reads` bind the original native manifest and exact parsed
configuration preimages, including required observed absences. Missing
configuration provenance fails closed. Workspace-local archives are first copied
to declared outputs; read digests come from the snapshots consumed by Zig.
Update file URLs reject parent components and decoded backslashes rather than
normalizing their spelling into a different source. External origins are
authenticated by the proposed native pin, not workspace read preconditions.
Ordinary builds reject unpinned URL dependencies only when their source branch
is selected, allowing an update target to repair the manifest without compiling
its consumers.

## Dependency Resolver Contract

A target kind resolver owns ecosystem dependency semantics in Starlark,
including version selection, source identity and native-compatible lockfile
encoding. Generic graph actions acquire metadata and immutable sources. A
native tool may evaluate executable manifests or verify a specified source,
but must not silently select dependencies for a completed integration. Existing
native-manager importers are intermediate integrations.

The Mix family exports the experimental pure
`mix_resolve`, `mix_version_matches` and `mix_encode_lock` helpers described in
the [`mix_dependencies` reference](/docs/reference/prelude/mix_dependencies#experimental-prelude-owned-hex-selection).
The public Hex adapter uses them to converge declarations and propose native
lock bytes. `mix_hex_source` verifies and extracts pinned packages;
`mix_hex_metadata` acquires signed candidate records; `mix_source_metadata`
evaluates source manifests and can acquire a resolver-owned immutable Git source;
and `mix_resolved_dependencies` aggregates the
settled closure with a lock proposal. Source manifest evaluation uses Struo's
owned Mix project DSL on BEAM, not native Mix graph APIs. Native project
discovery uses the same owned evaluator. Supported executable Elixir retains
helper-module and environment semantics; unsupported Mix APIs fail without a
native fallback. Selected native Mix module names are reserved against source
compilation and overrides. Lockfiles must contain literal maps. Metadata
acquisition and manifest evaluation do not choose versions. This is not a
tamper-proof execution boundary: immutable runtime/input closure and stronger
private result transport remain incomplete, and metadata actions stay
uncached. Builds do not apply source edits. Legacy Hex
pins request authenticated outer checksums before acquisition. Git reference
selection and lock-option matching belong to the prelude. Matching native pins
need no reference refresh; missing pins use retained advertised references,
including peeled annotated tags, followed by immutable commit acquisition.
The generated source target exposes `mix_metadata` and `mix_source` providers;
its compile target depends on that source and its direct compiled dependencies.
Mix and Rebar manifests are evaluated privately without resolving their children.
Mix project configuration compares regex patterns and options, not the runtime's
compiled regex representation. Distinct regex values with the same pattern and
options in one configuration are rejected. Manually assembled or modified regex
structs and regex dependency requirements are unsupported.
Generated source metadata targets carry `_mix_source_app` and
`_mix_source_manager` for both local and acquired sources, including Rebar-only
path dependencies. Both native and projected evaluations use this identity.
Resolver-owned `_mix_repository_root` keeps the acquired repository separate from
`_mix_source_root`, the project subdirectory. Mix and Rebar compilation stage and
digest the full repository tree while running from the project subdirectory.
Checkout-owned Rebar dependencies evaluate configuration in their native
directory and capture the resulting source tree with the sanitized configuration,
including config-generated files. Acquired immutable sources evaluate
configuration in their private stage. Both compile from staged sources.
Generated `mix_source_metadata` targets carry `_mix_git_submodules = true` for
native declarations requesting recursive submodules. Acquisition preserves
each nested gitlink revision, and native locks retain `submodules: true`.
Sparse Git checkouts, credentialed transports, Rebar source overrides
and regex requirements remain unsupported. Checked-in graph snapshots
retain the materialized-source compatibility reader.

Hex registry HTTP responses use `fetch_response` with a public-key trust digest
and explicit `metadata_refresh` generation, defaulting to `initial`. Offline
requests restore retained responses or fail without contacting the origin.
Native Hex verifies signatures and package/repository identities before the
Starlark selector consumes candidate records. Change the generation to request
new candidates rather than relying on time-based refresh.
Retained response authority is independent of the target output destination.
Metadata acquisition requires a cache provider with conditional first-writer
establishment, which Tuist's
ordinary action-cache service does not provide. These restrictions do not
apply to restoring already-pinned Hex source artifacts.

Mix source metadata walks the literal selected source directory and projects
its files plus declared supporting inputs at workspace-relative paths, pruning
generated state. Native source paths are not interpreted as globs.
Its uncached native comparison preserves value and map-key types and rejects a
projection that changes dependency declarations or serializable project
configuration, including compiler paths and options. Empty-directory context,
location-dependent configuration and nonserializable project values are
unsupported. Root and dependency metadata actions use uncached
`read-only-workspace` execution with network denied and private scratch space.
Generated root targets set `_mix_root`, `_mix_manifest` and `_mix_lockfile`;
resolver-owned `_mix_publication` carries original byte, absence and membership
and permission preconditions into the lock proposal. Automatic native-project
discovery also uses uncached read-only execution. Ambient reads and arbitrary
host observations remain outside complete publication authority; comparing
projections is not an access trace for executable manifests. Read-only queries
refuse incomplete or stale definitions. Builds and test discovery re-evaluate
uncached declaration producers without marking their observations complete.
The selected declaration
controls keyed environment values and explicit removals; isolation-critical
overrides and source symlinks fail rather than changing native semantics.

Automatic umbrella adaptation records the direct root-owned package names
referenced by its children in `_mix_promised_apps`. Initial and continuation
rounds preserve those typed package promises until the root solution settles.
Only actual umbrella children are omitted from root package compilation;
other path dependencies compile with the root's locked dependency set.

Compiled package outputs must retain compiler-generated resources alongside
static package resources. Restoring a cached package must restore both, without
requiring generated files to remain in the dependency's source checkout. Static
resource staging must not replace directories containing compiler outputs.

Rust `rust_test` targets default to the built-in libtest harness.
Set `use_libtest_harness = false` to compile a crate's custom `main` with
`cfg(test)` instead. Custom harnesses must expose libtest-compatible listing,
filtering and result output to the generic test runner; see
[`rust_test`](/reference/prelude/rust_test).

Cargo workspace discovery resolves dependencies through graph
metadata producers and pinned `cargo_source` targets.
The `cargo_workspace` attribute `metadata_refresh` is a nonblank string, defaulting
to `retained-v1`. Registry and Git metadata observations remain retained for
that identity, including not-found responses. Change the value explicitly to
observe a newly published package or an updated reference at the same origin;
unchanged identities reuse retained metadata without refetching. This changes
metadata observation identity, not native lock pins or build-cache policy.
Wrong types and blank values are rejected before acquisition.

On Unix, set `STRUO_CARGO_CACHE=1` to let locked crates.io builds reuse Cargo's
local sparse index and crate archives from an absolute `CARGO_HOME` (default
`$HOME/.cargo`). Struo checks cached index records against the lock's versions
and checksums and verifies each archive before extraction. Missing, unreadable,
or invalid entries fall back to the registry. Struo still reads registry
configuration and uses the complete registry index if the lock cannot resolve
the graph. This opt-in trusts Cargo's local index metadata; use it only with a
cache you trust. Custom registry indexes, lockfile proposals, and explicit
`metadata_refresh` generations use their normal observation paths.

Compiler configuration is captured before deferred lowering and changes invalidate
the resulting graph. When target `cfg(...)` rustflags require a compiler probe,
opaque `@response-file` arguments are rejected; inline their arguments in Cargo
build or target rustflags instead.
The `cargo_registry_metadata` kind takes a `url` and retains a bounded response.
Its optional `git_revision` resolves a Cargo-admissible historical expression
to one exact commit before source acquisition. `git_object_prefix = true`
requires a unique hexadecimal object prefix instead of reference-name fallback.
The `cargo_source` kind takes a `url` and native SHA-256 `checksum`, extracts one crate,
and exposes its `source_root`. An exact Git `revision` selects repository
acquisition instead; `checksum` is then an empty string. Git submodules are
acquired recursively at their recorded gitlink commits, not their latest branches.
Generated Rust targets retain their acquisition
producer through the `source_deps` dependency role. Registry metadata discovery
follows the solver's current candidate branch, including workspace-wide lock
selection and feature requests, before acquiring the selected archives. It
walks already-known active branches to batch metadata requests from the same
registry, without prefetching disabled optional dependencies. It
requests alternative candidates' dependency metadata only when backtracking
needs them; unselected historical candidates do not require their registries
to be available.

Local path packages inherit fields and dependency definitions from their own
Cargo workspace, including an explicit `package.workspace` or a parent
workspace. Selecting a workspace member's manifest still discovers its owning
workspace. Workspace-owner manifests and their discovery observations remain
part of graph invalidation.

This path supports configured sparse registries, sparse source replacements,
commit-pinned Git registry indexes, and workspace-local directory replacements
for registry packages. Directory metadata producers use `directory` and
`package_name` with an empty `url`; source producers use `directory` with the
selected native package `checksum`. They snapshot each selected package before
deferred lowering checks its manifest and checksum metadata against selection,
verifies present declared files, and rejects symlinks. Lock proposals retain
directory membership and positive and negative manifest observations, so a
new candidate invalidates an older proposal. Disabled optional packages still
participate in lock selection but do not acquire sources or compile.
Experimental Git package acquisition
retains native v4 lock pins, resolves repository path siblings and workspace
inheritance, and binds later-discovered edges to the same pinned source.
Internal Git reference identities use the native v4 lockfile's form encoding,
including literal plus signs and slashes, rather than metadata's display text.
An unqualified revision matching both a tag and a branch selects the tag,
matching native Cargo; explicit branch selectors still select the branch.
An unqualified revision does not infer a branch when no tag exists. Use
`branch = "name"` for an ordinary branch dependency.
Fresh short commit IDs and ancestry expressions such as `origin/main~1` or
`release^{commit}` resolve through a separate retained Git metadata action.
Native reference qualification is preserved: bare `HEAD`, bare branch names
and ancestry operators on fully qualified `refs/` selectors do not gain
fallbacks from the generic Git observer. Historical lookup covers fetched
branches, tags and advertised HEAD, not reflogs or unreachable custom history.
Multiple retained revisions of one reference, malformed unrelated manifests and
duplicate repository package identities are not yet fully supported. Manifest patch/replace declarations
are rejected rather than delegated to native dependency selection.
Graph-owned manifest loading rejects artifact dependency declarations with
`cargo.artifact_dependency` instead of treating them as ordinary library
dependencies. This includes workspace-inherited artifact declarations, but does
not reject ordinary target-specific dependencies. Use ordinary library
dependencies or build with native Cargo until artifact dependency units are
supported. Nonempty dependency overrides through `paths` or `[patch]` in
the captured `.cargo/config` or `.cargo/config.toml` produce
`cargo.config_override`. Remove the overrides, import a provenance-bound
`metadata_file` snapshot, or build with native Cargo. These failures never
invoke native resolution automatically.
Explicit provenance-bound `metadata_file` snapshots retain their import path,
including vendored sources and validated host/target selection. The snapshot
must be included in `resolver_inputs` (or `srcs` when `resolver_inputs` is empty)
and bind the declared manifests and lock.
Without a snapshot, `cargo_dependencies` supports local path-only selection;
`build_script_sources` selectors use the resolved local package identities even
when Cargo.lock is absent. Versioned `vendor_dir` layouts remain available
without modifying the original path packages or creating a lockfile.
External dependencies fail closed instead of invoking native Cargo. Likewise,
`cargo_workspace` with `vendor_dir` requires a bound snapshot for external
dependencies, including manifests using patch/replace. Use `cargo_workspace`
without `vendor_dir` for supported graph-owned registry/Git selection and
acquisition. Unsupported patch/replace selection still requires a bound
snapshot until graph support is implemented.

The published `rust-binary-with-crate` starter uses `cargo_workspace` with a
native lock pin for the external `itoa` crate. Its registry metadata and source
archive are acquired by graph actions, so building it requires registry access
or previously cached graph outputs. It does not use a vendored tree or a
host-bound metadata snapshot. It is discoverable under `cargo_workspace` and
`rust_binary`. The `cargo_dependencies` kind instead ships a
`cargo-path-dependencies` starter for its supported local path-selection mode.
Use the graph-owned starter when external registry or Git resolution is needed.

Struo's own patched workspace retains an explicit native preparation step:
`mise run release:prepare-rust-graph-deps` prepares vendored dependencies and
provenance-bound metadata imports before graph commands run. This bootstrap is
not graph-owned resolution and still requires native Cargo, Python 3.11 or newer,
and source access when its prepared inputs change. Struo validates the imported inputs and
selection; it never silently regenerates them by invoking native Cargo.

Discovery does not create or rewrite Cargo.lock. Each first-party workspace
package lowers in two parts. Its libraries and binaries lower after the
manifests of the packages `cargo build` selects for them, and of those
packages' incoming feature/context ancestors, are available. Its tests,
examples and `-dev` variants lower after the manifests that `cargo test`
selection reaches. Each part's dependency crates compile while unrelated
archives arrive, and libraries never wait on archives only tests read.
The `cargo_graph_definitions` kind marks declaration completion without compiling
any package. Libraries and binaries retain, through `resolution_deps`, a join of
the build parts and of every test part that reads only archives the build
parts read. Tests retain a join of every part. A build therefore downloads no
archive that only tests read. When the workspace has such archives, read-only
queries report `deferred_graph_incomplete` after a build until a test run or a
build of a test target settles the remaining definitions; otherwise both joins
are the same and a build settles the whole graph. These markers never depend on
Rust compilation.
Build-script source mappings conservatively retain the all-manifest boundary.
Lowering does not compile disabled optional packages or inactive platform units.
Normal and build registry dependencies of a still-unlowered consumer or compile
unit can compile independently through manifest-ready `cargo_compile_unit`
boundaries, for both target and host units. The consumer or compile-unit
promise commits these through `defer_graph(build_deps = ...)`, and the final
target retains them through `readiness_deps`. Each boundary discovers the
manifest's library/proc-macro kind before selecting one concrete compiler
target, and `cargo_compile_unit`'s own `readiness_deps` does not delay early
output handoff (`waits = False`). Definition gates remain free of compiler
dependencies. Independent-checkout restoration is tested with
a disjoint conditional `file://` object store after deleting the first checkout,
its HOME and the registry origin. This does not establish network-service
acceptance. Workspace members and external packages share equivalent host/target
units; differing features or dependency identities propagate separate host units.

When a lockfile pins registry packages, the first metadata round also declares
two `cargo_source_set` targets per workspace package. A second callback over the
same index observations reads the version graph from the lockfile, applies the
feature and platform activation that selection uses, and emits the source
producers each package's compile units reach, once without development
dependencies and once with them, so archives download while selection is being
solved. A package's library and binary promises commit the first set and its
test and example promises the second, through `defer_graph(build_deps = ...)`,
and its final targets retain their set through `acquisition_deps`. A set never decides what is built: selection requests each
source by the same name, and a lockfile that selection cannot follow leaves the
set smaller or holding sources that selection does not use. Lock updates and
workspaces without registry pins declare no set.

With pins under `struo.lock/crates/<package>/`, `cargo_workspace` reads them
instead of `Cargo.lock` and fails with `lock.stale` when they do
not satisfy the manifests. A crate takes the version its `uses` list names, or
else the highest pinned version its requirement accepts.

`cargo_lockfile` resolves the native package graph without compiling or fetching
crate archives. It emits an immutable `Cargo.lock` and `proposal.json` through
the generated `cargo_lock_output` target. Its `manifest` and `lockfile`
attributes default to `Cargo.toml` and `Cargo.lock`; the manifest must be a
declared source. Local and workspace manifests, optional lock/configuration
files and their absence are retained as source-publication preconditions.
The `update` policy defaults to `retained`, preserving compatible native pins
and byte-identical unchanged locks. `all` reselects every package. Change the
`metadata_refresh` identity, default `retained-v1`, to request new registry
observations rather than reuse a retained metadata snapshot.

Building this target never changes source files. Run `struo edit sources` with
its proposal and output directory to validate with `--check`, then explicitly
apply it. A changed manifest, lockfile or previously absent configuration
rejects the stale proposal. Updates preserve the native lock format, including
existing format versions. Literal workspaces and path dependencies are
supported; membership globs, symlink traversal and patch/replace selection are
not yet supported for publication. Annotated Git tag proposals, including
fully qualified tag revisions and repository path siblings, are checked against
native Cargo. After explicit application, native Cargo accepts the result with
`--locked --offline`. Broader Git update policies and non-sparse registry
publication remain unverified. A virtual
workspace root's patch/replace declarations also fail closed. Directory,
local-registry and Git source replacements are rejected before acquisition,
never ignored in favor of the original registry. Literal workspace paths
accept ordinary `.` and `..` components while retaining symlink checks.
This target does not claim complete native source/configuration discovery
outside the supported workspace scope.

The `cargo-registry-package` starter demonstrates explicit registry metadata,
checksum-pinned acquisition, definition completion and compile readiness with
a real registry crate and runnable consumer. Each helper kind exposes this
module-owned starter through schema discovery. Both lockfile kinds expose
`cargo-native-lockfile`, which produces proposed bytes without changing sources.

The resolver receives a restricted context:

- `ctx["label"]`: package, name, and stable target identifier.
- `ctx["attr"]`: typed owner attributes. `ctx["attrs"]` is an equivalent
  spelling for resolver compatibility.
- `ctx["configuration"]`: normalized target operating system, architecture,
  and ordered selection tokens.
- `ctx["configuration_preimages"]`: workspace-relative `struo.toml` paths
  mapped to SHA-256 digests of the exact bytes parsed during loading, or
  `None` for explicitly observed absence. The entire value is `None` when
  targets were supplied without recorded loading provenance. A missing key
  means unknown, not absent. Use these retained preimages for source-update
  guards; hashing configuration again cannot bind previously parsed attributes.
  Pass the needed preimages through deferred arguments. Loading fails if
  repeated reads disagree or recorded configuration/discovery inputs change.
- `ctx["srcs"]`: declared build source patterns, relative to the owner package
  except for `.struo/` paths, which refer to runtime state at the workspace root.
- `ctx["files"]`: resolver input files decoded as text, keyed by path relative
  to the owner package. Non-empty `resolver_inputs` patterns define this map.
  When the list is empty or omitted, `srcs` is used for compatibility.

Resolver files are limited to 16 mebibytes per file and 64 mebibytes in total
for one target. Use `resolver_inputs` to keep binary, generated, or large build
sources out of this text-only context while retaining them in `srcs` for build
actions. A resolver should consume bounded text such as a manifest, lock file,
or checked-in graph snapshot.

Initial resolution runs while the graph loads and cannot declare actions or
outputs. It may evaluate executable manifests through generic host discovery
primitives, but version selection and lockfile updates remain prelude-owned.
Return metadata-producing targets and deferred callbacks for network discovery
and source acquisition instead of delegating selection to a native manager.
Results must be deterministic for declared files, target attributes, module
source, configuration and recorded discovery inputs. Source updates are explicit
transactions, never implicit effects of loading, building or cache restoration.

The compact return form is a list of target records. The detailed form also
chooses owner roots and adds resolver-owned attributes to the owner:

```python
def _resolve(ctx):
    return {
        "targets": [
            {
                "name": "package-1.2.3",
                "kind": "ecosystem_package",
                "deps": ["./transitive-4.5.6"],
                "dependencies": {
                    "build_deps": ["./build-helper-2.0.0"],
                },
                "srcs": ["third_party/package-1.2.3/src/**"],
                "attrs": {
                    "version": "1.2.3",
                    "content_hash": "...",
                },
            },
        ],
        "roots": ["package-1.2.3"],
        "attrs": {
            "resolution_state": "locked",
        },
    }
```

Each target record accepts only `name`, `kind`, `deps`, `dependencies`, `srcs`,
`visibility`, and `attrs`. Dependency references and exact visibility entries
use the same syntax as a manifest, including `./name` for a target in the owner
package. A bare root name that matches an emitted target is also package-local.
When `roots` is omitted, every emitted target becomes an owner dependency.
The target-set object can return `fallback_targets` with the same target-record
format, but without dependencies or resolver kinds. These are never implicit
owner roots. They are added after ordinary resolution only where no declared
or normally emitted target has the same ID and the graph has capacity. If
multiple fallbacks share an ID, the first in resolution order wins.
Fallback output also has a shared conversion budget. Candidates beyond it are
omitted without blocking ordinary target resolution.
The target-set object can also return `owner_srcs`, literal package-relative paths
to append to the owner after resolution. Use it for inputs discovered during
resolution that should appear in graph fingerprints and changed-path ownership.
Resolver-owned and synthetic attributes must be declared in their target kind
schemas, including internal bookkeeping attributes. A resolver attribute
cannot replace a value declared by the owner target. Expansion stops at
100,000 workspace targets so a recursive resolver cannot grow the graph
without bound.

Built-in native workspace resolvers record first-party test target names in
the non-configurable `_default_test_roots` attribute. Targetless `struo test`
and native command compatibility adapters use that metadata to avoid running
test suites that belong only to resolved dependencies. When a changed file is
owned only by seed targets that declare the attribute, such as a native
manifest no generated target claims, `struo query affected-tests` selects
those first-party tests. A custom resolver can
use the same convention by declaring the attribute as `list<string>` on its
seed target kind and returning the generated test names through `attrs`.
The seed can also return `_workspace_test_inputs`, a non-configurable
`list<string>` of package-relative globs. A matching change selects all its
`_default_test_roots` in addition to tests selected by ordinary input ownership.

Swift package builds use `swift_package_workspace`, whose Starlark resolver owns
dependency selection and lowers settled packages into graph actions. The legacy
`swift_package_dependencies` kind accepts explicitly supplied, input-bound graph
snapshots for read-only inspection only. It never invokes native graph discovery.
Its build verb and lazy-native-resolution mode fail with
`swift_package_native_solver_removed`, including when a vendor tree or network
permission is configured. Migrate to the workspace kind instead of relying on
native build flags or a delegated linker provider.

A generated target can declare the non-configurable boolean `_default_build`
attribute and set it to `false` to opt out of targetless `struo build`. It
still builds when named, included by `--all`, or needed as a prerequisite.

A target kind can declare the non-configurable boolean
`srcs_respect_gitignore`. When true, `struo query graph-fingerprint` skips
untracked sources matched by `.gitignore` files inside the workspace.
Tracked files and sources matching workspace-relative globs in any target's
non-configurable `srcs_ignore_exceptions` list remain in the fingerprint.
Resolvers can report shared exceptions once on their workspace seed.
Explicit `srcs_exclude` globs still take precedence. These settings do not
change `srcs` globs or path ownership in `affected-tests`.

A resolver can also narrow which changed paths select a generated target's
tests. `struo query affected-tests` matches a target's `srcs` unless the target
sets the non-configurable `_affected_srcs` attribute, a `list<string>` of globs
relative to the target's package; then it matches those instead, still minus
`srcs_exclude`. A path in `srcs` that they leave out selects the target's
tests only when one of the files its `_affected_mentions` globs select, minus
`_affected_mentions_exclude`, names the path or a directory it lies in,
relative to the workspace, to the directory those globs start from, or to a
directory above that one. A search does not enter a directory that
`srcs_exclude` or `_affected_mentions_exclude` removes with a `/**` pattern. Struo searches those files only while
answering the query, so graph loading reads none of them. A path no target
claims this way selects no tests. A seed may set `_affected_srcs = ["**/*"]`
to say that a file none of its generated targets claims, such as a README,
changes none of its tests, as the Nx and Turborepo resolvers do. Such a seed
selects nothing for a file outside its own `srcs` and leaves those files to
other owners, and the nearest-package fallback then skips targets that set
`_affected_srcs`. Use these when `srcs` must cover a whole
directory for staging or input discovery but only some of its files can change
the target's tests. The Cargo resolver sets them for workspace packages.

A target kind can declare `verb("affected-inputs", [])` to answer
affected test selection separately from execution metadata. For kinds that
declare it, this verb replaces the metadata provider for affected test
selection. Return additional workspace-relative `affected_inputs` or
`affected_input_patterns`, or `{}` if the graph declarations cover all
affected paths. This verb does not produce actions or change test
discovery. Kinds without it can still supply those fields in metadata.

A resolver can also declare `_affected_extra_srcs`, a non-configurable map
with `include` and `exclude` lists of package-relative globs. A changed path
matching `include` and not `exclude` is an additional input, even if it no
longer exists. These exclusions do not change the target's ordinary source
ownership. Turborepo uses this for explicit task inputs outside the package.

A resolver can also connect tests to targets they do not build from. The
non-configurable `_affected_deps` attribute, a `list<string>` of target names
written like `deps` entries, makes a changed input of any named target select
this target's tests, followed transitively through further `deps` and
`_affected_deps`. Builds do not wait for those targets. The Nx resolver sets it
to one task of each upstream project, so a change to a project selects the
tests of the projects that depend on it, as `nx affected` does.

The Nx resolver emits `nx_task` for ordinary tasks and `nx_test` for test
suites, and records every first-party test in `_default_test_roots`. Both
kinds carry resolver-owned `executor_graph`, `workspace_outputs`, and
`_affected_deps` attributes.
Live discovery uses Nx's full project-graph API rather than its display graph,
retaining external package nodes required by compiler executors. Plugin actions
consume that canonical graph through Nx's executor API without delegating
scheduling or caching to Nx. `nx_test` publishes `struo_test_info`
and normalized suite results, without case listing, filtering, or sharding.
Workspace inputs conservatively cover shared sources, with declared generated
outputs excluded and declared environment inputs inherited into action hashes.
Dependency output snapshots, including transitive snapshots, are explicit action
inputs so generated content changes invalidate consumers. Test targets also
execute through the build verb when used as prerequisites.

The Turborepo resolver loads workspace manifests and Turbo configuration in
Struo to emit `turbo_task` and `turbo_test`. Explicit graph snapshots remain
supported inputs; native query and dry-run commands are not graph loaders.
It records every test in `_default_test_roots`,
and bridges script-less tasks to the runnable tasks behind them. Its actions
declare the package, its internal workspace dependencies, installed packages,
and transitive upstream output snapshots as inputs, and unpack missing upstream
outputs before running. They use no `clean_paths`, `create_dirs`, or stream
redirection, so every remote execution provider accepts them.

A resolver can also return a non-configurable `_display_name` string for the
owner. Generic run reporting uses it as the user-facing label without knowing
which target kind produced it. When absent, reporting uses the target label.

Each ecosystem's Starlark module owns dependency selection, convergence and
native-compatible lock encoding. Native executables may evaluate executable
manifests or acquire and verify an explicitly selected source. Manifest
evaluation must not silently select a different dependency graph. The generic
runtime does not parse ecosystem manifests or impose one version-selection
algorithm. Existing importers that delegate solving to native managers are
intermediate integrations.

See [Ecosystems: Resolve third-party dependencies in the graph](/guide/graph/ecosystems#resolve-third-party-dependencies-in-the-graph)
for the shared update, source-materialization, query, and first-party consumer
workflow.

### Deferred graph discovery (experimental)

Deferred discovery is experimental. Builds persist settled definitions with
their loading evidence, producer source digests and observed inputs. Read-only
queries and affected-test selection reuse that graph only while the evidence
still holds, without running metadata actions or contacting their origins.
Uncached producers, inherited metadata environments and observed host commands
cannot provide read-only replay evidence.
Graph inspection and test selection reject unresolved promises with a
`deferred_graph_incomplete` diagnostic rather than presenting a partial graph
as complete. A cold or invalidated graph must first be settled by a build.

A build also shares its settled definitions with other checkouts that use the
same cache directory, such as a second clone or Git worktree. A build in
another checkout takes them when its initial graph is the same apart from the
workspace path and the same evidence holds at its own location, and keeps them
as its own record for read-only queries. Evidence read from a producer output
that the checkout has not restored yet is skipped in that build and checked by
the next one, so producers whose outputs feed discovery must write the same
outputs for the same inputs, as any cacheable action must. Definitions that
name the workspace path in a way that cannot be rewritten exactly stay in the
checkout that settled them.

A resolver may return `deferred` alongside `targets` and `roots`:

```python
defer_graph(
    key = "discover-package",
    after = ["./package-metadata"],
    implementation = "expand_package",
    promises = {"package": "package_library"},
    args = {"selected_version": "1.2.3"},
    read = {"./package-metadata": ["manifest.json"]},
)
```

`defer_graph` returns a dictionary to place in `deferred`. `args` is captured
when `defer_graph` is called: later changes to the value passed in do not
reach the callback, while changes made to the returned dictionary do. `args`
must convert to JSON: lists, tuples, string-keyed dictionaries, strings,
integers, booleans and `None`.

The callback must be an exported function. `promises` maps package-local target
names to known target kinds, preserving their provider contracts while their
definitions are pending. Only reachable requests execute, after their declared
producers complete. Independent ready consumers need not wait for unrelated
metadata producers.

Set `after_any = True` to invoke a shared request once at least one declared
producer has completed, instead of waiting for all of them. `after` must be
nonempty. The callback receives a snapshot: `inputs`, `outputs` and `digests`
contain only producers ready when it was scheduled, while `after` still lists
every declared producer. Emitted definitions inherit only that snapshot's
producer provenance and the request's existing definition provenance. The
callback runs once per key, not once per completion. Forward any unfinished
promises through a new request whose `after` contains the remaining producers.
Arrival order must not change the final dependency selection: publish only
definitions whose constraints are settled. Early callbacks are subject to
resource admission and the separate partial-snapshot allowance below. Inherited
provenance can conservatively include producers read by earlier continuations;
it is not guaranteed to be minimal or independent of completion order.

Optional `build_deps` maps promised local names to committed build-dependency
references, for example `{"package": ["./selected-library"]}`. Building that
promise also schedules those dependencies, even before its definition is ready.
Unlike `after`, these edges do not delay the callback. They do not provide
callback inputs or add definition provenance. Definition-only discovery ignores
them. Only the requested promises contribute build demand; other promises in
the same request do not make their children reachable. Each final definition
must retain its committed dependencies as ordinary dependency edges, and each
continuation must preserve them in `build_deps`. Do not declare speculative or
optional dependencies before selection has committed to building them.
References must identify already declared targets or typed deferred promises;
they do not trigger discovery of otherwise unloaded native packages.

Optional `selectors` maps literal package-local target-name prefixes to typed
promise names in the same request, for example `{"generated_": "./ready"}`.
An explicit unknown target with a matching prefix discovers only that anchor's
convergence chain, then looks up the requested target. The chain must publish
the target before fulfilling its anchor. Existing exact targets take precedence;
unclaimed targets fail without trying unrelated owners. Overlapping claims with
different owners or anchors fail before discovery executes. Queries never run
discovery. Prefixes and anchors are nonempty single target-name segments;
optional leading `./` is normalized away. Each request allows 64 mappings,
1,024 bytes per prefix or anchor, and 16 KiB of mapping text combined. The
lookup catalog allows 1,024 distinct package/prefix claims.

Xcode package workspaces claim their generated package-target prefix through
the package catalog promise. You can build an inventoried package target in a
fresh invocation; Struo resolves that catalog before selecting the target.
This does not enable discovery in read-only queries.

The callback receives `args`, canonical `after` references, owner `label`,
`configuration`, `execution`, producer `outputs` and output `digests`.
`ctx["inputs"][producer]` is a sorted list of output records, each containing
`output`, `kind` (`"file"` or `"tree"`), sorted `entries`, and `files`.
The kind distinguishes a standalone file from a tree with a same-named entry.
Entry names and selected UTF-8 file
keys are relative to that output root; a single-file output uses its basename.
`read` globs select file contents, while enumeration includes unselected leaf
paths. Empty directories are not entries. Producer namespaces prevent equal
filenames from overwriting each other. Reads reject symlink roots, escaping
links and selected nonregular files. Limits are 16 MiB per selected file,
64 MiB shared by selected contents and retained continuation arguments,
100,000 filesystem entries and 16 MiB of path metadata per callback. Argument
accounting includes UTF-8 strings and object keys plus 512 bytes per JSON value,
so retaining entry lists across rounds cannot bypass the content budget.
Oversized continuations are rejected before publication. Enumeration admits
paths before queueing them, and callback execution reserves memory for input
conversion. These are per-request input limits, not a bound on arbitrary
callback computation or all argument allocations retained by a session.

A callback returns `{ "targets": [...], "deferred": [...] }`. It cannot change
owner roots or attributes, declare actions, or run host processes. Return a
metadata-producing target when more execution is needed. A continuation may
forward the same typed promises with a new key. Identical completed requests
reuse their definitions; conflicting same-key requests fail. Each build session
permits 1,024 full-snapshot requests plus 1,024 partial-snapshot requests. A
partial snapshot contains fewer producers than the normalized `after` list;
an empty `after` is full. Once partial capacity is exhausted, requests wait for
all producers instead of failing solely because early progress is unavailable.
Charges are taken at scheduling and retained across definition-only passes,
including cancelled or admission-waiting work, so a session schedules at most
2,048 callbacks. These are session-wide work limits, not recursion-depth limits
or per-package allowances. One request may fulfill multiple promises. Arbitrary
callbacks that branch into additional continuations on partial input can still
use more full requests than their all-producer equivalent. A separate limit
permits at most 100,000 graph targets. Emitted definitions are validated before
publication.

Callback results are memoized against their explicit inputs and observed host
reads. Reuse revalidates those observations, including file contents and
directory entries. Persisted graph replay separately validates the complete
loading and producer evidence. Metadata provenance survives continuation rounds
even when final targets do not expose metadata producers as provider dependencies.

Convergence belongs in the prelude. Merge all relevant constraints, aliases and
feature requests before publishing final compilation targets. Key deduplication
does not solve versions, merge traits, or make provisional backtracking choices
safe to compile. Ordinary cacheable commands have indefinite keyed reuse;
`cacheable = False` bypasses it. Use `fetch_response` for explicit metadata
refresh identities, retained observations and cache-only acquisition. It does
not perform conditional HTTP revalidation or interpret registry trust policies.

### Swift package metadata discovery (experimental)

The experimental `swift_package_workspace` and `xcode_workspace` importers use
`swift_package_metadata` and `swift_package_resolution_round` for graph-owned
selection. Selection, trait convergence and native lock encoding run in Starlark.
The callback returns metadata requests until
the selected closure settles; it never delegates version selection to SwiftPM.

The Swift package workspace also discovers single-file executables under the
root package's `Snippets/` directory. A snippet can import libraries exported
by the package, inherits its enabled traits, and does not replace a declared
product of the same name in the default build.
The seed exposes its catalog promise and one selector covering every target
name the catalog lowers, so an explicit package target can be built or tested
before the graph has settled.
When the root package contains a test module, its synthesized
`<PackageName>PackageTests` product takes precedence over an implicit
executable of the same name in the default build.

Deferred arguments include `roots`, `packages`, `pins`, `selection_name`,
`tools_version`, `swift`, and `toolchain_identity`. `current_tools_version`,
when supplied, selects the running toolchain's version-specific Git tags and
checks manifest compatibility; `tools_version` selects the root lock schema.
`previous_lock`, `origin_hash` and `mirrors` control native lock preservation.
The selection target emits `selection.json` and, when needed, immutable
`Package.resolved` bytes. It does not modify the source lockfile.
In the generated selection, workspace-contained local package and filesystem
dependency paths are relative to the workspace root (`.` for the root itself).
The source map lists only selected packages with source records. Native package
identities, selected Git locations, lock bytes, and publication guards are unchanged.

`swift_package_metadata(operation = "source_snapshot")` captures an explicit
`source_inputs` file inventory below the package-relative `source` directory.
The inventory must include `Package.swift`. It emits an uncompressed `source.tar`
and a `source` tree with the same relative file paths, excluding unlisted files.
Files must have portable 0644 or 0755 permissions. Other modes are rejected
rather than silently normalized or made more readable by artifact restoration.
Symlink files or ancestors, runtime-state directories and native
`Package.resolved` files are rejected. Updating the inventory replaces the
output tree, so removed members cannot remain visible to plugin planning.
The archive is an ordinary declared input to extraction; neither action runs
Swift tooling. This builds a supplied source view only. It does not certify
complete executable-manifest observations, enable selected plugins, or
authorize source lock publication. Input path checks run during analysis;
concurrent ancestor replacement and coherent capture of concurrently edited
sources are not guaranteed.

Both importers pass
`dependency_trust_identity` (default `anonymous-v1`) and
`dependency_refresh_identity` (default `initial`) to metadata observations.
Change the refresh identity to authorize observing changed references.
`dependency_cache_only` (default `false`) requires retained observations and
cached immutable source trees without contacting their origins. Manifest
evaluation remains uncached and requires the complete supplied source tree;
these options do not make manifest evaluation replayable.

The Xcode importer collects native project and SDK facts before deferred package
selection. It reads only the selected workspace's lock, or the selected project's
embedded workspace lock, without searching unrelated workspaces for matching
pins. Local product discovery evaluates optional candidate manifests in declared,
uncached, read-only actions. `swift_package_metadata(discovery = True)` accepts
exit code 1 and empty output for an unreadable optional manifest; a referenced
manifest remains required. Settled callbacks connect native product edges to
selected package products without running host commands. `xcode_package_catalog`
retains native build roots and first-party test metadata.
Native targets without unresolved product or import edges are declared at the
seed. Catalog continuations commit their native roots through `build_deps`, so
independent native targets can compile while package metadata is still pending.
Per-test coverage keeps combined lowering. No package compilation is released
before its version constraints and incoming traits settle.

Missing candidate lists produce `git_refs` actions using `fetch_response`
with `git+https://` or `git+file:///` URLs. Starlark validates the bounded raw
`ls-remote --symref` response, interprets branches and peeled tags, and orders
version candidates. Callers supply nonempty `trust_identity` and
`refresh_identity`. `cache_only` restricts both reference observation and
immutable source acquisition without changing their target identities.
Responses have an 8 MiB bound; malformed IDs, duplicate references, orphan
peeled tags and inconsistent symbolic references fail. SSH and credentialed
transports remain unsupported. Empty native reference output represents an
empty repository, not a transport failure.

Registry requirements use native shared and package-local
`.swiftpm/configuration/registries.json` mappings. `registry_metadata` actions
negotiate the Swift registry JSON protocol and retain content-type,
content-version and repeated pagination headers. Starlark validates every page
before selecting a version and validates release identity, version and the
source-archive SHA-256 before declaring `registry_archive` acquisition. The
`checksum` attribute supplies archive integrity; `registry_extract` requires
one package root containing `Package.swift`. These operations never invoke a
native resolver.

The experimental registry path accepts only unsigned releases allowed by the
native warning policy. Native v1/v2 archive fingerprints are checked without
modifying the fingerprint store. Signed releases, existing native signer
history, interactive/error unsigned policies, credential discovery and
`replaceScmWithRegistry` fail closed. Scope/package trust-root overrides cannot
weaken the global or registry unsigned policy. A retained release observation
is not a replacement for native signature verification or signer continuity.

Missing sources for full revision-pinned source-control candidates produce
`source` actions using `git_acquire`. Submodules are fetched recursively at
the exact revisions recorded in each Git tree. Resolved submodule URLs must
meet the same transport restrictions as the parent: anonymous HTTPS or
canonical absolute `file://` URLs, with local access forbidden for HTTPS parents.
Warm the recursive cache before
switching to offline mode; an older source cache that rejected submodules does
not satisfy this action. Both SHA-1 and SHA-256 commit IDs are supported.
Canonical local paths become UTF-8
percent-encoded file URLs. `sources` may instead bind a candidate's source key
to an explicit `{producer, path}`. Automatically acquired paths come from the
producer's sole tree output, not an assumed output-directory convention.
`tools` and `manifest` actions then invoke resolution-disabled Swift tooling
against that tree with declared environment and toolchain identity under
`read-only-workspace` confinement, denying network access and using private
runtime scratch. These actions are uncached because ambient reads are not
isolated. Unsupported confinement fails closed; network denial alone is not
a filesystem sandbox. Incompatible tools versions reject a candidate before
its manifest is evaluated; malformed manifest envelopes and other evaluation
failures remain errors.

Local unversioned candidates use observed working trees within the workspace.
Normalize equivalent lexical paths before comparison and source-key generation;
use `.` when evaluating the workspace root. Their metadata actions declare
the complete enumerated local input set through `source_inputs`. The registered
importer keeps local targets inside its settled selection, including sibling
packages, so its selected traits govern their compilation. Root resolver input
paths are qualified by their owning Struo package before becoming action inputs.
Concrete compilation target names are scoped to the registered selection;
independent selections do not share targets merely because module identities
match.

`swift_package_lower_selected_graph` lowers one requested package from a
settled `selection`, explicit `sources` and producer-relative inventories.
`swift_package_selected_target_name` supplies matching promised target names.
Its arguments include the requested package `identity`, optional Apple `attrs`
and an optional `target_prefix`. Source records distinguish `kind = "file"`
from `kind = "tree"`; read patterns must include Swift source, module maps,
Core Data models and current-version text used during lowering. Module aliases
are planned across settled package products, including transitive alias chains
and direct-reference suppression. Inactive trait and platform conditions do not
contribute alias edges. Destination and macOS host variants use separate alias
plans. Divergent terminal self-renames fail. Generated target names include a
digest of the original package/module tuple; host variants append `_MacroHost`.
Implicit asset resources are derived from declared source inventories during
lowering, without an extra filesystem-discovery process.

`swift_package_xcode_roots(objects, project, project_path = "")` translates
only the selected project's package references into requirements. It ignores
unreferenced objects and supports exact versions, bounded ranges, next-major
and next-minor bounds, branches, revisions and local package paths.

The caller must settle all relevant constraints and incoming traits before
publishing compile targets. Selected-package plugins remain guarded until
resolution-free planning and execution confinement are integrated. This
surface does not yet replace native production resolution or prove
compile-before-unrelated-fetch, remote-cache replay or affected-test precision.

### Explicit source publication

`swift_package_lock_update` resolves a bounded static native declaration grammar
in Starlark and emits native lock bytes plus `publication-requirements.json`. Supply native
files through `srcs = ["Package.*"]`. Its resolver parses captured root bytes;
every selected immutable source tree supplies its own captured `Package.swift`
to the same parser. No executable evaluator can assert publication constraints.
The boundary accepts tools 5.0 through 5.10 and 6.0 through 6.4 literal `Package`
declarations and source-control requirements only. For tools 5.2 and newer,
all non-test targets must be reachable from explicit products; transitive
selection retains product/local-target edges and excludes test-only edges.
Tools versions newer than 6.4, ambiguous implicit products, traits, aliases,
registry/local path dependencies, alternate manifests and workspace SwiftPM
configuration fail closed. See the [Swift packages guide](/docs/guide/graph/swift-packages)
for the exact supported syntax. Publication remains explicitly blocked: the
requirements record is not a transaction, and generation-time exclusion of
external/shared native configuration does not certify apply-time equivalence.
Generic read-only external-file/environment preconditions are still required.
Executable
build discovery remains uncached and authority-incomplete; this target does not
override its cache or affected-test policy.

A resolver can produce proposed native lock bytes and a JSON transaction as
ordinary declared outputs. No special proposal constructor is required. Emit
the encoded JSON document with `write_path`:

```json
{
  "reads": [{"path": "manifest.json", "expected": {"kind": "sha256", "digest": "<raw-byte SHA-256>"}}],
  "directories": [{"path": "", "entries": ["manifest.json", "native.lock"], "exclude": [".struo"]}],
  "updates": [{
    "destination": "native.lock",
    "expected": {"kind": "sha256", "digest": "<original raw-byte SHA-256>"},
    "change": {"kind": "output", "path": "proposed.lock", "digest": "<proposed raw-byte BLAKE3>"}
  }]
}
```

Use `expected = {"kind": "absent"}` only for observed absence and
`change = {"kind": "delete"}` for explicit deletion. Output paths are relative
to a separately supplied output root. Capture all semantic input guards from
the same snapshot used for selection. Hash original `ctx["files"]` text with
`content_digest(text, "sha256")`, before decoding or rewriting it; use retained
`configuration_preimages` for parsed workspace configuration. A fresh host hash
cannot establish what an earlier parser consumed. Directory guards contain
sorted shallow membership, not recursive globs. Declare every traversed
directory, and exclude runtime state explicitly.
For permission-sensitive inputs, include `mode` on a present-file read guard,
captured from the same snapshot with `host_file_mode`. It is the exact POSIX
permission bits, including special bits, in the range 0 through 4095. Absent-file
guards cannot carry a mode; differing duplicate guards are rejected. Omission
keeps the byte-only contract. These guards do not capture ownership or ACLs.
Directory guards also accept optional `mode`, captured with `host_path_mode`
from the traversed directory. The same permission-bit bounds and duplicate
consistency rules apply. Publication checks membership and mode through the
opened directory, both before staging and before source replacement.

Use `guards` for read-only inputs outside the workspace or in the environment:

```json
{
  "guards": [
    {"kind": "file", "root": "/absolute/config", "read": {"path": "settings", "expected": {"kind": "absent"}}},
    {"kind": "directory", "root": "/absolute/config", "directory": {"path": "", "entries": [], "exclude": []}},
    {"kind": "environment", "name": "RESOLUTION_POLICY", "expected": {"kind": "sha256", "digest": "<raw-value SHA-256>"}}
  ],
  "updates": []
}
```

External roots must be canonical absolute UTF-8 directories. File and directory
guards reuse the relative-path, absence, mode and shallow-membership contracts
above. They never authorize writes outside the workspace. Publication retains
one handle per root, then rechecks its identity and expectations after staging.
Environment guards compare raw value bytes without storing them in the proposal;
an absent variable differs from a present empty value. These host-bound guards
must come from the selection snapshot, not fresh observations at apply time.
Recovery does not require the old external inputs or environment to remain
available. All guards share the transaction's record and encoded-size budgets.
External writers must also remain quiescent during the final validation and
source replacement; these checks do not create an atomic host-input snapshot.

Apply with `struo edit sources --file proposal.json --outputs <output-root>`;
add `--check` for a read-only preflight. Builds, queries and cache restoration
never publish source changes implicitly. Publication validates every output and
preimage before mutation, serializes cooperating writers and retains a durable
recovery journal. `struo edit recover-sources` recovers interrupted publication
without overwriting externally changed files. This is recoverable publication,
not a multi-file atomic rename: readers can observe intermediate states, and
noncooperating writers must be quiescent during mutation. Symlinks, hard-linked
destinations, missing parents and cross-filesystem publication fail closed.
Transactions are limited to 512 KiB of encoded JSON and require Linux or macOS.

## System dependencies

Declare system tools and libraries as targets in the same graph as your project
and its external packages. Each target that needs a system dependency declares
an edge to it. Struo can then build or restore that dependency independently.

Use `system_dependency` with `attrs.package` to select a built-in pin. Run
`struo query schema system_dependency` for the supported names. Struo ships
the checksum with each versioned name. No local Nix installation, metadata
file, or registry lookup is required. For example:

```toml
[[target]]
name = "suffixes"
kind = "system_dependency"
attrs.package = "publicsuffix-list-2024-10-25"
```

The `rust` and `rust-1.82.0` packages provide a workspace toolchain instead
of an `artifact_root`. Set `attrs.toolchain` on a root `cargo_workspace` to
the name of the root `system_dependency` target. `rust` reads the root
`rust-toolchain.toml`. Both names require channel `1.82.0` if that file
exists, with no extra targets or components and only the minimal profile.

From the workspace root, `struo build`, `struo run` and `struo test` prepare
the compiler when they need to resolve the Cargo workspace. A target that
Struo can resolve independently can still build locally or remotely without
downloading Rust. Scripts can use their own system dependencies without it.

The declared compiler takes precedence over Mise. Cargo build scripts can
still request host helpers through `build_script_tools`. Struo caches each
toolchain archive separately and mounts the verified distribution read-only.
This requires x86_64 Linux, Bubblewrap and user namespaces. Actions that use
this compiler run locally, with one compiler selection per invocation. Use
`struo run` for binaries that depend on the private loader.

For a custom Nixpkgs output, omit `attrs.package` and put its reviewed
binary-cache `.narinfo` in `srcs`. Struo reads the `References`, `URL`, and
SHA-256 `NarHash` from it, and accepts archives compressed with xz or zstd as
well as uncompressed ones. `NarHash` covers the uncompressed archive, so a cache
can recompress a package without breaking the pin. The output must not reference
other store paths. Struo expands the archive into a private build directory. It
uses `https://cache.nixos.org` by default; set `attrs.binary_caches` to try other
mirrors. It never updates `/nix/store` or resolves a moving Nixpkgs revision.

Select the package only from targets that need it. A Starlark target kind
declares an `artifact` dependency, reads its `artifact_root`, and lists the
consumed paths as action inputs. Invoke a tool for the execution platform;
link a library built for the target architecture and ABI. The package does
not change the workspace's `PATH`. Products with Nix store references require
a compatible store layout and are not supported by this import.

For an executable, declare `dep("artifact_tools", ["artifact"])` and pass
the same environment and inputs to the action:

```python
env = {}
roots = _artifact_tool_inputs(ctx, {"GEN_ROOT": "tools/generator"}, env)
out = declare_output("generated.txt")
run_action(argv = [roots[0] + "/bin/generate"], env = env, inputs = roots, outputs = [out], stdout = out)
```

This binding requests tool isolation, as do the Cargo and Xcode
bindings below. Simply listing a library as an input does not. Struo stages
copies of the declared inputs and restricts host access to the command's
runtime, system libraries, shell and any explicit helper programs. The
action cannot search the host's `PATH`. Linux requires Bubblewrap with user
namespaces and macOS requires `sandbox-exec`. The same restrictions apply on
remote workers. Managed Struo workers supply their own launcher. Other images
must install the matching Struo binary at `/usr/local/bin/struo`. Give each
action a private working tree and allow the sandbox to run inside the worker.
If the launcher or sandbox is unavailable, Struo fails the action.

Struo resolves a bare entry command such as `sh` in `/bin`, `/usr/bin`, then
`/usr/local/bin`, never through the caller's `PATH`. For Tuist and Docker,
the selected worker image identifies the system shell and entry command.
Other placements use the coordinator's executable digests. Explicit helper
digests always have to match on the executing machine. A mismatch fails the
action instead of caching a result from a different executable.

Try the Linux x86-64 library example in an empty directory:

```sh
struo edit materialize-example system_dependency system-dependency-minimal
struo --format json build musl
rm -r .struo/out
struo --format json build musl
test -f .struo/out/musl/root/lib/libc.a
```

With a fresh cache the first build misses and the second restores the deleted
library from Struo's cache. For a package that no public cache has, evaluate a
pinned Nixpkgs revision on a Nix-capable machine and build the exact output.
Export it with `nix copy --to 'file:///absolute/cache' <store-path>`, commit the
resulting `.narinfo`, and serve its `nar/` directory as a mirror. Use trusted
metadata from that worker or verify substitutes with Nix before committing
their metadata. Struo trusts the checked-in pin; it does not verify Nix
substituter signatures or fetch metadata from the mirror during an ordinary
build.

### Build a frozen derivation on a remote worker

When a package has no usable binary substitute, declare its exact derivation
and output instead of a `.narinfo`:

```toml
[[target]]
name = "generator"
kind = "system_dependency"
srcs = ["generator-inputs.export"]

[target.attrs]
derivation = "/nix/store/<derivation-hash>-generator.drv"
store_output = "/nix/store/<output-hash>-generator"
system = "x86_64-linux"
```

Prepare the export on a trusted Nix machine: evaluate the package at a pinned
Nixpkgs revision and realize its build inputs. Use `nix-store --export` to
bundle the `.drv`, the realized build inputs, and their transitive store paths.
Exclude the result being built. Struo hashes the export as an action input;
ordinary builds do not evaluate Nixpkgs or install Nix on the client.

Use a pinned Linux worker environment with Nix, Bash, bubblewrap, xz, and
support for nested user and network namespaces. Install the Struo Nix realizer
as a worker executable and put `nix-store`, `bwrap`, and `xz` on its system
`PATH`. Set the `environment` below to the same immutable
identifier as the execution provider's image, and `realizer` to its installed
path:

```toml
[infrastructure.execution.properties.nix]
schema_version = 1
environment = "<pinned worker environment>"
system = "x86_64-linux"
realizer = "/usr/local/bin/struo-nix-realize"
```

Run `struo build --remote generator`, or select a target that depends on
it. `struo exec --remote` also passes the selected executor to tool producers.
On a miss, the worker builds one derivation in a temporary Nix store with
network and substitutes disabled, then returns the archive. Struo extracts it
as an `artifact_root` like an imported package. On a hit, Struo restores the
artifact without compiling it again. The worker rejects missing build inputs
and outputs with Nix store references. A build does not switch from binary
import to compilation automatically. Use `nix_closure` to schedule missing
prerequisites instead of supplying them all in the export.
Source mode requires an explicit remote selection; local event-trigger runs
can use binary imports.

### Schedule missing prerequisites with a frozen graph

Use `nix_closure` when Struo should build and cache the prerequisites as
separate graph actions. On a trusted preparation machine, use Nix 2.34 to
evaluate a pinned Nixpkgs revision and set `drv` to the exact root `.drv` path.
Run the Struo Nix freeze helper (installed here as `struo-nix-freeze`, with
Python 3.9 or later) with that path and a new output directory:

```sh
struo-nix-freeze "$drv" frozen
```

It writes `graph.json` and `seed.export` without building the scheduled
derivations. Pass `--prebuilt /nix/store/<hash>-name.drv` for each of the
prerequisites you have already realized, for example a compiler bootstrap or
a source fetcher that needs network access. The helper includes their outputs
and store references in the seed. Keep both generated files together and
review them as build inputs. The `nix-closure-frozen-graph` starter shows this
layout; replace its placeholder `graph.json` and `seed.export` with the
helper's output before building.

```toml
[[target]]
name = "generator"
kind = "nix_closure"
srcs = ["frozen/graph.json"]

[target.attrs]
seed_export = "frozen/seed.export"
derivation = "/nix/store/<derivation-hash>-generator.drv"
store_output = "/nix/store/<output-hash>-generator"
system = "x86_64-linux"
```

Use the current worker realizer and set `schema_version = 2` in the worker
configuration above. Run `struo build --remote generator`. Delete the
generated output and repeat with the same shared cache to restore it without
realizing the derivations again. Consumers bind `generator` the same way as
`system_dependency`; the two kinds supply the same `artifact_root` contract.

Struo plans only derivations reachable from the selected root. Each worker
imports its direct prerequisites into a fresh store and builds one derivation.
Intermediate store exports retain the references needed by downstream Nix
builders. Only the final output must be relocatable outside `/nix/store`.
Scheduled derivations must run on the same Nix system and have known output
paths. The worker runs without network access or Nix substitutes, and the seed
must exclude outputs scheduled for compilation. Updating the shared seed
invalidates actions that consume it. Struo does not run Nix on the client.

### Bind tools to native consumers

Keep Cargo dependencies in `Cargo.toml` and `Cargo.lock`. On the
`cargo_workspace` target in `struo.toml`, bind a package to the crate whose
`build.rs` needs it:

```toml
[target.attrs]
bind.proto_codegen = { PROTOC_ROOT = "tools/protoc" }
bind.openssl-sys = { OPENSSL_DIR = "openssl" }
```

`proto_codegen` is a Cargo workspace package. `openssl-sys` comes from the
registry: any package in the resolved graph can be bound. A name that isn't in
the resolved graph fails with the closest package names, even when you build
only one target. Its build script can
read `PROTOC_ROOT` and invoke `bin/protoc` below it. Other crates, even those
with their own build scripts, receive neither the dependency nor the variable.
This does not add linker flags or link libraries to the Rust product.

The bound build script keeps its compiler drivers, Cargo metadata helpers and
resolved `build_script_tools`. Set `build_script_tools = []` to omit optional
host tools. Struo exposes individual files, not complete host installations.
Tools that need additional programs, headers, SDKs or runtime data must bring
those inputs with them. A compiler version probe does not imply that its
entire host SDK is available.

On an `xcode_workspace` target, name the native target and its shell phase:

```toml
[target.attrs]
bind.App."Generate API" = { PROTOC_ROOT = "tools/protoc" }
bind."*".SwiftLint = { SWIFTLINT_ROOT = "tools/swiftlint" }
```

That phase can invoke `"$PROTOC_ROOT/bin/protoc"`. The `*` entry binds the
`SwiftLint` phase in every target that has one, including targets added later. The other phases do not
receive the variable or add the tree to their action inputs. Phase cacheability
still follows the Xcode input and output declarations. Xcode, the SDK, and
signing identities still come from a compatible executor.

Use workspace-relative target IDs for both bindings. Tool roots are declared
action inputs and do not modify `PATH`. Event triggers use the dependency
closure of each selected target, so no extra declaration is needed in a
trigger. For scripts, use the [`tool` header](/guide/scripted/caching/#use-a-tool-from-the-build-graph).

## Tool Requirements

`tool(name, executables = [], expose = [])` adds a tool requirement to the
target kind schema and to every loaded graph target of that kind. `name`
matches a key in the workspace `mise.toml`. `executables` lists the commands
the target kind may invoke and defaults to the tool name.

`expose` lists the subpaths of the tool's install root that an agent or
candidate sandbox may read, such as `bin` and `lib`. The install root is the
directory above the one holding the resolved executable, after following
symbolic links, such as a Rust sysroot or a Node installation. Each entry must
be a relative path without `..`, and one that resolves outside the install
root is refused. Without `expose`, a sandbox sees only the executable itself.
Expose the directories a tool runs from, never a tool's home with its
credentials, such as Cargo's `credentials.toml`. A tool installed under a
system path the sandbox already shows needs nothing more, and a tool that
exposes subpaths of a root other software shares, such as `/usr/local`, is
refused.

```python
rust_binary = target_kind(
    docs = "Builds a Rust executable.",
    tools = [tool("rust", executables = ["rustc"], expose = ["bin", "lib"])],
    verbs = [verb("build", ["binary"])],
    impl = _rust_binary_impl,
)
```

The requirements are returned by `struo query schema` and `struo query targets`,
so scheduling can collect the complete tool set as soon as the graph is
loaded. Script targets derive the same requirement from their declared
runtime.

Struo carries a fixed mise version with each release. On first use it downloads
the matching mise release binary, verifies its published checksum, and stores
it in Struo's data directory. A developer-installed mise is never required.
When a graph build session starts, Struo resolves declared executable names from
the workspace tool environment and attempts installation when a tool is not
ready. If workspace resolution fails, an available host executable can be used
instead. Mise shims are not treated as concrete tool executables, so a shim
cannot silently route an action back through a developer's global configuration.
Command actions and scripts then run through `mise exec` with implicit
installation disabled. Struo authorizes the selected workspace configuration for
these managed invocations while keeping user-global mise configuration isolated.

## Starter Examples

`examples` points at runnable starter bundles for a target kind. Each declaration
provides the example slug, title, selection hint, and package-relative path. The
bundle itself is a real workspace directory with manifests and sources.
Use examples when a caller should be able to discover the target kind, choose a
starter by intent, and materialize a working target without reading
prose docs.

`example(slug, name, use_when, path = None, platforms = None, entrypoint = None)` defaults `path` to
`examples/<slug>`. Paths are resolved relative to the module package,
validated during schema loading, and loaded only when a caller requests
that specific example. If the advertised kind only appears after a build
settles a deferred expansion, set `entrypoint` to the kind of the starter's
concrete seed target. The starter must still validate before execution and
exercise the advertised kind in an execution check.

```python
apple_library = target_kind(
    docs = "Compiles Swift, Objective-C, C, and C++ sources into a linkable Apple module.",
    attrs = [
        attr("platform", "string", required = True, docs = "Apple platform"),
    ],
    providers = ["apple_linkable", "apple_module"],
    verbs = [verb("build", ["default"])],
    examples = [
        example(
            "apple-library-minimal",
            name = "Minimal Apple library",
            use_when = "You want a small Swift static library.",
        ),
        example(
            "apple-library-with-objc",
            name = "Apple library with mixed Swift and Objective-C",
            use_when = "Your Swift interface calls into Objective-C sources.",
        ),
    ],
    impl = _apple_library_impl,
)
```

`struo query target-kinds` lists the available target kinds with their starter
example slugs. Use `struo query schema <kind> --format json` for the full
target kind contract and lightweight example descriptors:

```sh
struo query schema apple_library --format json
```

```json
{
  "kind": "apple_library",
  "examples": [
    {
      "slug": "apple-library-minimal",
      "name": "Minimal Apple library",
      "use_when": "Start a small Apple library target."
    }
  ]
}
```

Agents should use `use_when` to pick the closest starter, then materialize it
without copying file payloads through model context:

```sh
struo edit materialize-example apple_library apple-library-minimal
```

Fetch the file bundle only when the caller needs to inspect or adapt it:

```sh
struo query example apple_library apple-library-minimal --format json
```

```json
{
  "slug": "apple-library-minimal",
  "name": "Minimal Apple library",
  "use_when": "Start a small Apple library target.",
  "files": [
    {
      "path": "apps/Hello/struo.toml",
      "contents": "[[target]]\nname = \"Hello\"\nkind = \"apple_library\"\n..."
    }
  ]
}
```

Text files use `contents`. Binary files use `contents_base64` so direct
materialization preserves their exact bytes.

[Model Context Protocol](https://modelcontextprotocol.io/) callers use
`struo_list_target_kinds` and `struo_query_schema` for discovery, then
`struo_materialize_example` for direct setup or `struo_query_example` to inspect
the file bundle. Repository contributors can run
`mise run examples:verify-portable` to materialize and execute the portable
starter set.

## External Rule Assimilation

A project module can reproduce the useful portion of a rule or plugin that
Struo has never seen before. The coding harness owns the translation and keeps
it with the project. Struo supplies the typed schema, validation, generic action
primitives, execution, cache, and evidence surfaces.

Start by fetching the authoritative source:

```sh
struo query external-source https://example.com/rules/write_file.star --format json
```

The fetch accepts public HTTPS text, does not follow redirects, and returns at
most the requested byte limit. Its digest lets the harness remember which
upstream content it interpreted. Use a final raw source, registry, or
documentation address instead of an unbounded repository page.

Query the authoring contract instead of assuming that a remembered primitive
signature is still current:

```sh
struo query module-contract --format json
```

The result contains the declaration helper source, schema invariants,
implementation context, analysis primitives, action primitives, maintenance
invariants, module registration, and runnable starters. For test modules it
also returns a matching target table and an exact normalized result example.
Attribute defaults in schemas are descriptive strings and do not insert
runtime values. An implementation uses `ctx["attr"].get(...)` when an optional
attribute needs a fallback. After writing the project module, validate it in
isolation:

```sh
struo query validate-module modules/generated_text.star --format json
```

Attach the upstream relationship to the local target kind:

```python
generated_text = target_kind(
    docs = "Generates one text file from declared lines.",
    attrs = [
        attr("output", "string", required = True, configurable = False),
        attr("lines", "list<string>", required = True),
    ],
    providers = ["generated_file"],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference(
            "Example Build",
            "write_file",
            "https://example.com/rules/write_file.star",
            "Replicate the requested generated-file node and no unrelated graph nodes.",
            content_digest = "digest returned by struo_fetch_external_source",
        ),
    ],
    impl = _generated_text_impl,
)
```

`source_reference(...)` is descriptive metadata, not executable trust. It is
returned by target kind discovery so a future maintenance pass can refetch the
source, compare its digest, and decide whether the local translation needs an
update. Set `content_digest` only after a complete, untruncated fetch. Omit it
for documentation-only references.

Translate only the dependency closure necessary for the user's requested
verb. Keep everything else in the source build. Invoke tools directly
with argument lists, declare inputs and outputs, and use portable setup
primitives instead of hiding graph work in a shell command. Then validate the
module, target tables, and complete workspace before executing the verb
and checking fresh evidence.

## Implementation Context

An implementation receives `ctx` with generic graph data:

- `ctx["label"]`: `package`, `name`, and stable `id`.
- `ctx["attr"]`: typed attributes after manifest parsing.
- `ctx["srcs"]`: source patterns from the target, followed by the `files` of
  its `srcs` dependencies (see [Generated Sources](#generated-sources)).
- `ctx["deps"]`: provider records returned by analyzed dependencies.
- `ctx["deps_by_role"]`: provider records grouped by the dependency roles
  declared in the target kind schema. The `deps` entry contains the same
  providers as `ctx["deps"]`.
- `ctx["build_dir"]`: workspace-relative output directory for the
  target.
- `ctx["scratch_dir"]`: workspace-relative scratch directory for
  action-private helper files that are materialized before an action
  runs but are not durable target outputs.
- `ctx["verb"]`: active verb being analyzed.
- `ctx["run"]`: run request options. `ctx["run"]["visible"]` is true when
  the caller requested a visible runtime interface. `ctx["run"]["args"]`
  contains caller arguments for the run verb and is empty for other
  verbs. Their interpretation is target-kind-specific.
- `ctx["test"]`: test request options. `ctx["test"]["filters"]` contains
  stable semantic unit identifiers selected for this test execution. Target
  kinds that declare case filtering translate these identifiers into native
  runner arguments. `ctx["test"]["batch_id"]` is a stable batch identifier
  during automatically scheduled execution and is `None` for a normal
  whole-target execution.

The implementation returns a dictionary of provider fields. Downstream
target kinds should read provider fields from `ctx["deps"]` or
`ctx["deps_by_role"]` instead of inspecting target identities.

Each dependency occurrence has its own mutable provider lists and dictionaries,
including nested containers. You can mutate them without affecting another
consumer, another occurrence of the dependency, or a different dependency role.
Within one invocation, `ctx["deps"]` and `ctx["deps_by_role"]["deps"]` share the
same providers. Struo reuses immutable provider values across consumers and
resolves transitive-set references in the consuming workspace.

### Selected execution context

`ctx["execution"]` and `execution_context()` expose the same selected
execution binding dictionary, or `None` when no binding is selected.
The global also returns `None` outside active analysis, including schema
evaluation. Both surfaces are available in resolver callbacks and deferred
action planners.

The dictionary contains `provider` and, when configured, `executor`,
`environment`, `account`, `project`, and `properties`. Empty properties and
unset optional fields are omitted. Properties are generic JSON data owned
and validated by target kinds, not interpreted by Struo. Configure them in
`[infrastructure.execution.properties]`. An explicit compute selection
receives those properties only if its provider matches the configured
execution provider. Execution properties participate in analysis,
configuration, and command identities as part of the selected binding.

The selected execution context describes where declared commands will run,
not the coordinator. `host_os()` and `host_arch()` still describe the real
coordinator, and `host_*` discovery still runs there. A target kind declaring
commands for another environment should use its execution properties rather
than coordinator tool paths.

Rust target kinds declare every file matched by `srcs` as a compiler action
input, including non-Rust files embedded at compile time. `compile_data` adds
compile-time files outside those source patterns. Source-file presentation
remains limited to Rust sources.

Local Rust compiler actions reserve an estimated 512 MiB each from the shared
resource pool. Local build scripts reserve 512 MiB per declared job, so a native
build script with four jobs reserves four CPU slots and 2 GiB. These are
admission estimates, not per-process memory limits. `--memory-limit` sets
the command's total memory budget. Provider-backed Rust actions retain a
2 GiB allocation because isolated workers may enforce it as a hard limit.

Cargo seeds expose `build_script_sources`, a map from an external consumer
package selector to sibling destination paths and locked package source files.
The built-in resolver emits `_cargo_build_script_sources` output-to-host-file
mappings and an isolated materialized package root. Analysis snapshots each
mapped file with `materialize_host_file` and includes it in the build-script
action inputs. These are source dependencies, not compiled provider edges.
The mapping set identifies the layout, preventing obsolete sibling files from
remaining beside the active package after a declaration changes.
Destination overlap and the reserved package root are checked case-insensitively.
Destination components admit only ASCII letters, digits, `._-`, with no trailing
dots or Windows device basenames; source filenames retain Unicode support.
Consumer and provider selectors must uniquely match Cargo.lock for snapshot
imports, or the resolved package identities for local path-only selection; an active
consumer's provider must also be present in selected metadata. Mappings for
consumers absent from both selected host and target metadata are inactive. The lock inventory is
passed internally without changing metadata snapshot provenance requirements.
See [sibling package sources](/guide/graph/rust/#build-scripts-that-read-sibling-packages)
for the public manifest contract and path restrictions.

A resolver or implementation reports an actionable failure by calling `fail` with the text
`struo.diagnostic.v1 ` followed by one JSON object holding `code`, `message`,
and optionally `attribute` and `repairs`. The engine attaches the target and
returns a structured diagnostic with those fields, so agents receive the same
`code`, `attribute`, and `repairs` shape as schema validation. Any other
failure text is reported as a generic analysis failure. Actionable resolver
diagnostics stay attached to the resolver owner rather than preventing unrelated
targets from loading. Selecting that owner or a dependent target still fails with
the diagnostic and its repairs. Unexpected resolver evaluation failures remain
fatal to graph loading.

When an artifact has different link-time and runtime dependency closures,
publish those closures as separate provider fields. Do not flatten them into
one transitive list. Runtime bundle records should retain the owning target,
bundle path, module name, and complete file outputs so final packaging actions
can de-duplicate, materialize, and sign the closure without rediscovering the
graph.

## Host Globals

Target kind implementations can use these generic primitives:

Modules are trusted analysis code. `host_command` executes on the host while
the graph is loading, so load modules only from trusted sources and reserve it
for deterministic discovery. It must not mutate workspace sources or the build
output tree, and resolver scratch state belongs only under `.struo/tmp`. Prefer
declared lock files and checked-in graph snapshots when a package manager can
supply them. Build work and source fetching belong in explicit actions or a
separate update workflow.

- `host_arch()` and `host_os()` return normalized host identifiers.
- `host_env(name, default = "")` returns one host environment variable, or
  `default` when it is unset. Pass `default = None` to distinguish an unset
  variable from an explicitly empty string. `preserve_absence = True` is an
  equivalent shorthand for `default = None` when no explicit default is supplied.
  Outside active analysis it returns the selected default. All forms record
  the same presence-aware observation. Non-UTF-8 values fail rather than being
  treated as absent.
- `host_env_snapshot(name, include_value = False)` returns `{"state": ..., "value": ...}`
  from one named environment read. `state` is `{"kind": "absent"}` or
  `{"kind": "sha256", "digest": "<raw-value SHA-256>"}`, matching source-publication
  environment guards. Present empty and non-UTF-8 values retain their own digests.
  `value` is `None` unless `include_value = True` and the value is UTF-8. Only the
  name and state digest enter the retained observation, never the value. Changing
  the raw value or its presence invalidates replay. Outside active analysis the
  result has absent state and `None` value. This named observation does not certify
  native home/configuration discovery or a complete executable input closure.
- `host_environment_sha256()` returns and observes a digest of the complete
  inherited environment without persisting its names or values. Call it before
  discovery commands whose answers depend on undeclared inherited variables.
  Any environment change invalidates that observation, including changes to
  variables the command does not use. `host_cached_command` checks the inherited
  environment itself by running again, and does not need this call. Outside
  active analysis it returns `""`.
- `analysis_warning(message)` emits a non-fatal warning to standard error during
  active analysis. Warnings are not replayed from cached analysis.
- `workspace_root()` returns the absolute workspace root.
- `host_which(name)` resolves an executable on `PATH`.
- `host_path_executable(name, cwd = None)` searches only the process `PATH`,
  ignoring configured tool overrides. `name` must be a bare file name. Relative
  and empty `PATH` entries are checked relative to the absolute `cwd`, defaulting
  to the workspace root. The first matching candidate is returned lexically,
  even when relative; the function never skips it to prefer a later absolute
  path. A miss returns `""`. Only regular files with effective executable access
  qualify; access-check errors fail closed without a mode-bit fallback. This
  primitive requires POSIX access checks and UTF-8 candidate paths; unsupported
  platforms fail evaluation and cannot validate stored observations. Observations re-run
  this search, including previously missing and newly earlier candidates.
- `host_command(argv, env = {}, cwd = None, merge_stderr = False, check = True, max_output_bytes = None, read_only_workspace = False, allow_network_bind = False, files = {})`
  runs a discovery command and returns standard output. A non-zero exit status
  fails analysis unless `check = False`, which returns the captured output
  for idempotent setup that a later probe verifies. Arguments, environment
  values, the working directory, stream merging, `check`, and the output limit
  participate in the command-scoped cache key. When set, `cwd` must be an
  absolute path, normally derived from `workspace_root()`. Standard input is
  closed: discovery must not prompt or consume the caller's input. The
  command has a five-minute execution deadline. On Unix, remaining members of
  its process group are killed before output is read, including helpers whose
  parent has exited. Helpers that create a new session or process group are
  outside this cleanup boundary; on other platforms only the direct child is
  supervised. Discovery commands must not launch detached processes. The
  captured output is limited to 16 mebibytes by default. Pass
  `max_output_bytes` to raise that bound for a command whose answer is
  inherently large, such as a build system's dependency-closure action graph;
  the bound applies while capturing each stream and to the merged result,
  and is recorded with the observation so later validation re-runs the
  command under the same limit.
  Use `files` to pass large text inputs without putting them in command-line
  arguments. It maps relative paths to contents. In environment values,
  `{{struo.command_files}}` expands to the temporary directory containing
  those files. File contents are recorded verbatim for observation replay;
  do not pass secrets. Files are limited to 4096 entries and 16 mebibytes total.
  `files` cannot be combined with `read_only_workspace`.
  With `read_only_workspace = True`, the executable must be an absolute path
  (resolve it with `host_which`). The command reads original host paths but can
  write only a fresh private scratch directory, with network denied and no
  unconfined fallback. Only explicitly supplied environment variables are passed;
  `TMPDIR`, `TMP` and `TEMP` point to scratch, and `HOME` defaults there unless
  supplied. Scratch is removed after supervised process-group cleanup. Output
  uses bounded pipes rather than inherited writable files. This mode never
  memoizes output. On Linux (x86-64 and arm64) the command runs under Struo's
  ptrace tracer, and every path it read, probed, listed or executed, including
  paths it looked for and did not find, becomes an analysis observation in the
  form `run_action(track_reads = True)` describes. Later validation asks about
  each of those paths again instead of running the command, so the analysis
  can establish persistent graph and affected-query replay authority. On other
  hosts, or when a path cannot be described that way, the observations are
  marked incomplete and the analysis cannot establish that authority. Deferred
  callbacks still cannot launch host processes.
  `allow_network_bind = True` requires this confined mode and permits IP socket
  creation and binding without granting connections, listening or traffic.
  macOS adds only the Seatbelt bind permission; Linux retains an isolated network
  namespace and filters traffic and delegation syscalls. The inherited-descriptor
  sweep remains essential, since a preexisting listening socket can otherwise
  bypass a bind restriction. This option does not relax source-write confinement
  or change action policy. A command that connects a socket leaves its
  observations incomplete.
- `host_with_lock(name, callback)` is available only to graph resolvers. It runs a zero-argument callback while holding
  a workspace-local, cross-process lock. Use the same name for all readers
  and writers of a shared discovery directory. Return values and failures
  come from the callback. Calls cannot be nested, even with different names.
- `toolchain_facts(family, *, schema, reads = [], instance = None)` returns the
  committed facts record of the root `[toolchains.<name>]` instance of `family`
  that the target uses, or `None` when the workspace declares no instance of the
  family. It reads files only and never runs the toolchain. `schema` is the
  record schema the family writes; `reads` lists older schemas it still accepts,
  which load with a warning. `instance` names an instance explicitly, normally
  from the target's `toolchain` attribute. The record must match the instance's
  `family`, `select`, `platforms` and `components`, and its `digest` must match
  its canonical JSON. Every sidecar it lists is read and verified, and returned
  under `sidecars` by name. Records in a newer format fail with
  `toolchain_facts_unsupported`; any other mismatch fails with
  `toolchain_facts_stale`, naming the refresh command. The manifest, record and
  sidecars are recorded as observations.
- `toolchain_family(name, schema, roots, evidence, producer, components = {},
  default_components = [], read = {}, action_env = {}, accepts = None,
  actions = None, docs = "")` declares a toolchain family, exported from a module
  beside the target kinds that read its facts. `struo edit
  refresh-toolchain-facts` uses it to write the record of each instance whose
  `family` is `name`:

  - `roots` maps each root name to its locate rule: `{"env": ..., "candidates":
    [...]}`, where `candidates` are absolute globs, or `{"within": root, "path":
    relative}` for a root at a fixed path inside another root, so both always
    come from the same installation. Root names are unique across the family
    and its components.
  - `evidence` maps each root to its entries, each `{"kind": "file" | "tree" |
    "glob", "path": relative}`.
  - `read` maps each root to files, inside its evidence, whose text refresh
    reads at every candidate. A file that is missing, not UTF-8 text or larger
    than 1 mebibyte is left out.
  - `components` maps each component name to its own `roots`, `evidence` and
    `read`. An instance that lists no `components` gets `default_components`.
  - `action_env` becomes the record's `action_env`, mapping a variable to a list
    of `{"root": ..., "path": ...}` entries or to `None` to remove it.
  - `accepts(selector, candidates)` picks the installation. `candidates` maps
    each root with its own locate rule to a list of `{"files": {path: text}}`,
    in locate order, and the function returns a dict from those roots to list
    indexes, or a string that explains why no candidate fits, which refresh
    reports as `toolchain_unavailable`. Without `accepts`, the first candidate
    of each root wins.
  - `actions(selector, installation)` is optional, for facts that need a
    tool's output and not only its files. It receives the accepted
    installation as `{"files": ..., "components": [...], "paths": {root:
    placeholder}}` and returns a dict from action names, made of lowercase
    letters, digits and underscores, to `producer_action(argv, env = {},
    normalize = False)` values. Spell each root in `argv` and `env` with its
    placeholder from `paths`. Each action runs under the toolchain guard
    against the accepted evidence, with no inputs, the network denied, the
    family's `action_env`, and a scratch `HOME` and `TMPDIR`. A worker whose
    installation differs fails it with `toolchain_unavailable`, so one record
    never mixes installations. Its result is cached under that evidence. Its
    standard output, as UTF-8 text of at most 16 mebibytes, reaches the
    producer. With `normalize = True`, every spelling of a root in the
    output becomes that root's placeholder; otherwise an output that names a
    root fails with `toolchain_path_leak`. A non-zero exit fails the refresh
    with `toolchain_producer_failed`.
  - `producer(selector, installation)` receives `{"files": {root: {path:
    text}}, "components": [...], "paths": {...}, "outputs": {action:
    text}}` for the accepted installation and returns
    `{"record": {...}, "components": {name: {...}}, "sidecars": {name:
    value}}`. Refresh hashes only the accepted installation's evidence and
    adds the roots, evidence digests and `action_env` itself, so the producer
    returns only the family's own fields, with every path relative to a root.
    `toolchain_path_parts` does not apply to action output, which is text:
    a producer splits a placeholder off the text itself.

  These functions must be pure: they see the files the family listed and the
  actions' output, never a host path, and the same installation always
  produces the same record.
- `toolchain_path(instance, root, path)` returns an opaque path inside root
  `root` of toolchain instance `instance`. Where a toolchain is installed
  differs between machines, so analysis never sees it: the value renders as a
  `{{struo.toolchain:<instance>:<root>}}` placeholder followed by `path`, and
  only the toolchain guard on the executing host resolves it. `path` is
  root-relative, may not leave its root, and must be covered by the evidence
  entries of the instance's committed facts record. The value supports
  equality, ordering, hashing, `parent()` and `join(relative)`, and goes into
  `run_action` `argv` and `env`. Concatenation, `in`, `%` and `len()` fail,
  and `str()` returns a description that names no path.
  `is_toolchain_path(value)` tests for one, and `toolchain_path_parts(value)`
  returns `(instance, root, path)`. `toolchain_arg(template, *paths)`, such as
  `toolchain_arg("--include={}", headers)`, embeds paths in one argument.
- `toolchain_text(value)` returns the placeholder text of a `toolchain_path`
  or `toolchain_arg` as a plain string, for code that builds arguments by
  expanding variables or joining strings, such as a build setting whose value
  is a toolchain directory. `run_action` accepts the text anywhere in `argv`,
  `env` and argument files, and checks it like a `toolchain_path`: each
  placeholder must name a root the requirements include, and the path after
  it, up to whitespace or one of `:;,="'(){}` and `#`, must stay inside its
  root and be covered by the evidence. Host reads, host commands and
  `write_path` content reject the text, because the path it names exists only
  where the action runs.
- `toolchain_requirement(instance, platform, components, identity = "evidence")`
  declares that an action runs on `platform` against `instance`, using the
  listed components (`[]` for none). Pass a list of them to
  `run_action(requires_toolchain = ...)`. Every requirement of an action names
  the same platform. An action that names a root in `argv` or `env` must
  require its instance, and a component's roots are available only when the
  requirement lists that component. The requirement's execution identity,
  built from the record's evidence digests, its `action_env` and its
  `depends_on` instances, enters the action key. Other record fields, such as
  versions the producer reports, do not, so refreshing a record without
  changing the installation keeps every key. The variables the record's
  `action_env` controls cannot be set in `env`. `identity = "values"` also keys
  the action on checked selector values. `run_action(relocatable = True)`
  asserts that the outputs embed no toolchain root, and
  `normalize_roots = [...]` names declared outputs whose root spellings are
  rewritten to placeholders. A string that holds placeholder text is checked
  the same way as `toolchain_text` output.
  `json_decode(src, toolchain_paths = True)` and
  `plist_decode(src, toolchain_paths = True)` turn such strings in decoded
  planner output back into `toolchain_path` values, checking each against the
  evidence.

  Struo runs an action that requires a toolchain under the toolchain guard,
  a helper installed next to the `struo` executable, or wherever
  `STRUO_TOOLCHAIN_GUARD` names. Before the command runs, the guard finds
  each root the requirements allow, from its environment variable and then
  its candidate locations, and picks the installation whose files match the
  record's evidence digest for that root. It expands the placeholders and
  applies `action_env`. Unless `env` sets `TMPDIR`, it also gives the command
  a fresh temporary directory. After the command it checks the evidence
  again. Struo hashes an installation's evidence once per invocation; later
  checks compare only file metadata, such as size and change times, and hash
  the contents again only when that metadata changed. Several outcomes fail the action:

  - When no installation matches, the action fails with
    `toolchain_unavailable` before running. The error lists each installation
    found with its digest.
  - When an installation changed during the run, the outputs are deleted and
    the action fails with `toolchain_changed`.
  - When a relocatable action wrote a root's host path into an output that
    `normalize_roots` does not list, the outputs are deleted and the action
    fails with `toolchain_path_leak`.

  None of these results is cached. An action that is not relocatable is
  keyed on the installation this host matched, so its cached outputs, which
  may name that location, are not reused where the toolchain lives
  elsewhere. Only the local executor runs these actions; on another
  executor, and for an action that names a root without requiring its
  instance, the action fails with `toolchain_guard_unavailable`.
- `host_cached_command(argv, inputs, env = {}, cwd = None, check = True, identity = None, files = {}, merge_stderr = False)`
  persists successful discovery output across graph loads. `inputs` is the complete
  list of absolute input file or directory paths. Directory inputs observe recursive
  tree digests, including added, removed, and changed contents. For individually listed
  files, use a recorded walk or glob to track added and removed files.
  The executable contents, input contents, effective working directory and explicit
  environment select the answer. The inherited environment cannot be declared, so a
  stored answer is reused only under an inherited environment it was already given
  under, identified by a digest. Under any other environment the command runs again.
  An unchanged output keeps the stored answer and adds that environment to the ones
  remembered, up to 16 per slot, so a variable the command does not read costs one
  run per environment and does not invalidate graph replay or a build receipt. A
  changed output replaces the answer and invalidates what was derived from it. The
  working directory defaults to the workspace root; explicit paths must be absolute.
  An optional opaque `identity` string supplements the persistent cache key for
  caller-recorded facts such as absent files and directory membership. It does not
  record observations itself: derive it using observed host reads so graph replay
  also revalidates those facts. Changing it replaces the same command slot.
  Environment values are not written to the cache. The caller must declare every
  file the command reads and must not use this primitive for commands with side
  effects. The same execution deadline and process cleanup apply as for
  `host_command`. Output is bounded to 16 mebibytes. `merge_stderr = True` appends standard
  error to standard output, matching `host_command`; the default returns only standard
  output. Stream merging and `check` each select separate persisted command slots,
  so an unchecked answer cannot bypass a checked call. Failures are never persisted.
  With `check = False`, a non-zero exit returns the selected output without saving it.
  That analysis is also ineligible for graph replay, so a temporary failure
  cannot freeze an incomplete graph in the resolution cache.
  Records are replaced atomically and there is one slot per command configuration,
  rather than one slot per source edit.
  `files` maps canonical relative paths to UTF-8 contents, with at most 4096 files
  and 16 MiB of combined names and contents. Before a cache miss launches, these
  files are materialized under a private temporary root. Command arguments and explicitly supplied
  environment values replace `{{struo.command_files}}` with that root; `HOME` is
  not changed implicitly. Names and contents select the cached answer, not the
  random root. Setup errors prevent launch, and cleanup follows supervised process
  completion even on failure. Returned temporary paths are not durable artifacts.
  This setup does not confine the command or discover its semantic inputs.
  Executable and input contents are freshly checked before reuse; changed inputs
  during execution prevent publication. These checks are not an atomic snapshot
  against concurrent filesystem namespace changes.
- `host_git_checkout(url, revision, path, cache_root)` acquires a pinned Git
  commit using a shared bare repository under an absolute cache root. `revision`
  must be a full hexadecimal commit ID. `path` is an absolute workspace-local
  checkout path; its directory name and repository origin remain unchanged by
  reuse. Locks serialize updates to each shared repository and destination,
  while staging directories prevent failed initial acquisitions from publishing
  partial repositories or checkouts. Initial acquisition is a full mirror, so
  servers need not support shallow clients. Missing commits use a depth-one
  fetch, then an ordinary fetch if needed. Existing commits require no fetch.
  Each selected commit is retained by a cache ref so other worktrees cannot
  discard its objects. Checkout objects reference the shared repository, which
  must remain available while those checkouts are in use. A checkout belonging
  to a different URL fails with repair guidance rather than changing repositories
  silently. Git arguments and stderr are omitted from failures to avoid exposing
  URL credentials. This primitive returns `None` and records the detached HEAD.
  Inherited Git repository-location variables are cleared so they cannot redirect
  an acquisition into the caller's own checkout.
- `host_git_checkouts(repositories, cache_root)` acquires a list of
  `{"url": ..., "revision": ..., "path": ...}` records using the same contract
  as `host_git_checkout`. Destinations must be distinct and non-overlapping.
  Independent repositories run concurrently, with each acquisition reserving the
  default CPU and memory estimate from the command's shared resource pool.
  `--memory-limit` and `--cpu-limit` bound acquisition as well as execution.
  Updates to a shared repository still serialize under its lock. All workers
  finish before the call returns, including on failure; errors are reported in
  input order. The call returns `None` and records every detached HEAD on success.
- `host_symlink_target(path)` returns where a host symbolic link points, as
  written, or an empty string when the path is not a link. A planner uses it to
  declare the files a linked input depends on. Non-UTF-8 link targets are
  rejected rather than converted to different paths.
- `host_file_size(path)` returns the size in bytes of a host file, which a
  deferred planner uses to describe an artifact produced by an earlier action.
- `host_file_exists(path, no_follow = False)` checks whether a host path is a
  regular file. Set `no_follow = True` to reject symbolic links at that path.
  Replay uses the same link-following policy.
- `host_directory_exists(path, no_follow = False)` checks whether a host path
  is a directory. Set `no_follow = True` to reject a symbolic link at the final
  path component. The answer is recorded and rechecked with the same policy.
- `host_read_dir(path, exclude = [], max_entries = None)` returns the sorted entry names of a host
  directory, or an empty list when it is missing. Names in `exclude` are left
  out of the result and of the recorded answer, so replay ignores one of them
  appearing or disappearing later. Use it for entries the caller never reads,
  such as build output directories. A nonnegative `max_entries` bounds directory
  enumeration before allocating or sorting names and returns
  `{entries: [...], complete: bool}` instead of a list. The bound counts entries
  before exclusions. Truncated or unreadable listings set `complete` to false
  and cannot be replayed as complete observations. Replay uses the same bound.
- `host_path_exists(path)` checks whether a host path currently exists,
  including directories and symbolic links. Use it when a resolver probes a
  source tree rather than reads a regular file.
- `host_path_canonicalize(path)` returns the UTF-8 canonical spelling of an
  existing absolute host file or directory. Filesystem resolution follows each
  symbolic link before processing subsequent parent components, rather than
  normalizing the path lexically. Missing paths and non-UTF-8 results fail.
  The original and resolved paths are observed, and replay rechecks the result.
- `host_path_is_within(path, root)` canonicalizes two existing host paths and
  reports whether the first is contained by the second. Symbolic links are
  resolved before the containment check.
- `host_file_read(path, capture_errors = False, optional = False, max_bytes = None)` reads a host file as
  [Unicode Transformation Format, 8-bit (UTF-8)](https://www.unicode.org/faq/utf_bom.html#UTF8)
  text. With `capture_errors = True`, it returns `{value, error}`: valid text
  with `error = None`, or `value = None` and a nonempty error for invalid UTF-8.
  Both results record the raw file bytes for replay invalidation. I/O errors
  and files larger than 16 mebibytes still fail analysis by default. With
  `optional = True`, read failures return `None` (or the error envelope if
  requested) and prevent reuse of that analysis result.
  A nonnegative `max_bytes` lowers the 16 mebibyte limit before allocating file
  contents. It applies to metadata checks and streamed reads. Oversized files
  fail or take the optional-error path; text is never truncated.
- `host_file_mode(path)` returns the POSIX permission bits of a regular host
  file, including special bits, and records its mode for replay. Non-Unix hosts
  and nonregular files fail. It does not capture ownership or ACL contents.
- `host_path_mode(path)` does the same for a regular file or directory, recording
  both permission bits and whether the path was a directory. Replacing one type
  with the other invalidates replay even when permission bits remain unchanged.
- `host_file_cms_content(path)` reads a host file holding a
  [Cryptographic Message Syntax (CMS)](https://www.rfc-editor.org/rfc/rfc5652)
  `SignedData` message in DER or BER encoding and returns its encapsulated
  content as UTF-8 text. The signature is not verified, so treat the content
  as a description to validate rather than as trusted data. The 16 mebibyte
  file limit applies.
- `host_file_sha256(path)` returns a host file's
  [Secure Hash Algorithm 256-bit](https://csrc.nist.gov/pubs/fips/180-4/upd1/final)
  digest as lowercase hexadecimal text.
- `host_file_contains(path, needle)` checks host file text content and applies
  the same 16 mebibyte file limit.
- `glob_matches(pattern, path)` matches a supplied path string without reading
  the filesystem. It uses the same case-sensitive rules as `glob`: `*` and `?`
  do not cross path separators, `**` may, and leading dots need no special escape.
  Invalid patterns fail evaluation. It does not enumerate or observe directories.
- `glob_components(pattern)` splits a validated glob into path components without
  reading the filesystem. Separators inside character classes remain part of the
  class, including classes with a literal leading `]` or a leading `!`. Leading,
  trailing and repeated separators preserve empty components. Separator rules
  follow the host platform, matching `glob`.
- `_glob_literal(path)` converts a literal path into a glob matching that path
  by escaping `[`, `]`, `*` and `?`. Use it when native file inventories become
  `srcs` patterns; pass the original literal paths to compiler arguments.
- `glob(patterns, exclude = [], *, symlinks = None, ignore_files = [], ignore_symlinks = False, workspace_relative = False)` expands patterns under the active package,
  omits matches selected by package-relative exclude patterns, and returns
  sorted workspace-relative file paths. A pattern equal to a file a `srcs`
  dependency provides is returned as written, even before that file exists. With `workspace_relative = True`, both
  patterns and exclusions are relative to the workspace root instead. Runtime
  directories named `.struo` are omitted unless a root-package pattern explicitly starts with `.struo/`;
  adding that pattern does not widen other patterns. The optional keyword-only
  `symlinks = "reject"` rejects selected symbolic links and paths whose
  workspace-relative ancestors are symbolic links, including dangling links
  that ordinary expansion would omit. Excluded and unmatched links do not fail
  selection. The policy and ancestor observations participate in memoization
  and replay validation. Omitting the option preserves ordinary expansion.
  Rejecting symbolic links cannot be combined with `ignore_files` or
  `ignore_symlinks = True`.
  `ignore_files`
  names ignore files, such as `.gitignore`, whose rules also remove matches the
  way Git applies them: each file covers the directory it sits in, a nearer
  file overrides a farther one, and nothing under an excluded directory is
  included again. Only files inside the workspace count, never global or
  per-clone excludes, so two checkouts agree. Editing one of those files
  invalidates the analysis that used the glob. `ignore_symlinks` additionally
  omits symbolic-link matches rather than returning their logical paths.
- `walk_files(root, excluded_paths = [], excluded_names = [], include_empty_directories = False, *, workspace_relative = False)`
  walks a package-relative directory and returns sorted workspace-relative file
  and symbolic-link paths. Exact root-relative exclusions and file names prune
  whole trees before traversal. With `include_empty_directories = True`, every
  directory with no remaining entries is returned as well, so a consumer that
  copies the tree keeps it.
- `walk_symlinks(root, excluded_paths = [], excluded_names = [], *, workspace_relative = False)` walks a
  package-relative directory and returns one string per symbolic link, the
  link's workspace path and its target joined by a NUL character. It follows
  no link, so a planner learns every link and destination with one walk.
  For either walk, `workspace_relative = True` interprets `root` relative to
  the workspace instead of the active package.
- `walk_workspace_files(root, excluded_paths = [], excluded_names = [])` walks
  a workspace-relative directory without following symbolic links. Use it
  when a resolver must inspect a path shared by targets in different packages
  or explicitly snapshot a symbolic link whose destination is host managed.

Struo reserves names beginning with `.struo-scratch-` for disposable runtime
state. Globs and directory walks omit these entries and their descendants.
A walk rooted inside one of these directories returns an empty list.

- `declare_output(name)` reserves an output under the target build
  directory.
- `execution_path(path)` returns a stable command value for a
  workspace-relative path. Struo resolves it against the local, sandbox, or
  remote execution root immediately before launching the process. Use it for
  tools that require absolute paths without embedding a host workspace path in
  the action digest.
- `execution_tool(path, resolve, suffix = "")` binds an analysis-host
  executable to a tool on a locked, prepared worker. `resolve` is a direct
  argument vector run in the worker's locked environment; its stdout must be
  one absolute path. Struo appends the optional relative `suffix` and verifies
  that executable's SHA-256 against `path` before launching the action. A
  missing or different tool fails the action instead of silently selecting
  another version. Local execution and execution without a worker pool retain
  `path`. Bindings may appear inside `argv` and `env` values, including inline
  shell arguments, but not in generated files or response files. Toolchain
  probing remains on the analysis host; keep its versions aligned with the
  worker's lockfile.
- `cmd_args(args, use_arg_file = None, format = None, before_each = None)`
  creates a structured command-line fragment. `args` is a transitive set or a
  list of strings and transitive sets; each set contributes its items in
  place. `format` rewrites each item and must contain exactly one `{}`
  placeholder, as in `format = "-D{}"`. `before_each` adds a separate argument
  before each item, as in `before_each = "-I"`. When
  `use_arg_file` is set, it is a dictionary with `path` plus optional
  `format` and `arg_format`. The supported `format` value is
  `line-delimited`, which writes one argument per line without shell
  escaping. The caller chooses `path`; use `ctx["scratch_dir"]`
  for action-private helper files and `declare_output` for durable
  target outputs. `arg_format` defaults to `@{}` and must contain
  exactly one `{}` placeholder. Arguments retain shared set references and
  formatting until consumed, including arguments written to response files.
  Repeated fragments, duplicate list entries, and empty arguments retain their
  execution order. Line-delimited files still reject arguments containing a
  newline, including newlines introduced by formatting or `before_each`.
- `run_action(...)` records a command action for Struo to execute. Its optional keyword-only `history` reports a producer-owned logical identity for cross-run history, independently of execution and cache identity. Its optional `secrets` hands declared secrets to the command as environment variables; see [Secrets in actions](#secrets-in-actions).
- `action_history_key(namespace, components)` creates a bounded opaque descriptor for `run_action(history = ...)`. Use a versioned ASCII namespace (1–64 bytes) and 1–8 string components (2048 bytes total, no controls). Components are encoded as a canonical JSON array and SHA-256 hashed. Choose a stable owner, native operation and structural output variant; never use run IDs, action indices, cache digests, source revisions, display labels, absolute paths or credentials. Invalid optional metadata is omitted without failing analysis. Deferred children need their own explicit keys, while cached outcomes retain recorded keys. Older actions stay ungrouped.

Built-in history currently covers Rust compilation/build scripts/test-runner compilation, Go compilation, Kotlin native/JVM/test compilation, Zig compilation and delegated CMake builds. Other actions still have occurrence details but do not claim cross-run equivalence. Rust registry/git dependencies use resolver-directory, resolver logical label and source identity without revision/requested-ref or userinfo, package and native target names, a Cargo-compatible version bucket, phase, output triple, host-tool role and mobile variant/consumer. Crates.io index protocols normalize to one origin. Stable `1.x` versions share a bucket, `0.x` versions use the minor range, and `0.0.x` and prereleases stay exact. Workspace labels are version-independent; source-less generated dependency origins remain ungrouped. Target renames and incompatible versions start new histories. Producer derivation changes require a namespace version bump. The server omits ambiguous within-run keys from historical comparisons and qualifies first observations using retained reports.
- `write_path(path, content)` materializes generated text or byte-list
  files through normal actions.
- `copy_path(source, destination, inputs = [])` copies one workspace
  path by value. A directory symlink is materialized at the destination.
  Source paths are always action inputs; `inputs` adds any other paths read
  while deciding what to copy.
- `copy_path(source, destination, kind = "executable_file")` copies one file
  and marks the copy executable, for tools whose source file was generated
  without an executable mode.
- `copy_path(source, destination, kind = "tree", inputs = [])` replaces
  the destination with the supplied files and directory contents, preserving
  symlinks. Each source is automatically hashed as an input. Pass `[]` as the
  source to produce an empty directory. The destination cannot be the workspace root,
  and its parent path cannot traverse symlinks inside the workspace.
  Optional `exclude_names` skips each entry below a source root, with
  everything beneath it, whose name matches a pattern, at any depth. A pattern
  is an entry name or a `*suffix` pattern and cannot contain `/`:
  `["Headers", "*.tbd"]` skips `Headers`, `Resources/Headers`, and
  `Versions/A/Stub.tbd`. A source passed directly is always copied. Symlinks are
  copied as links, never followed.
- `copy_path(sources, destination, kind = "files", strip_prefix = root)`
  copies a list of files into the `destination` directory as one action. Each
  file lands at its path below `strip_prefix`, and a source outside it fails
  analysis. The outputs are the copied files rather than the directory, so
  several copies can fill one destination. Prefer it over one `copy_path` per
  file: every action pays its own cache lookup and upload.
- A `copy_path` call that repeats an earlier one in the same target, with the
  same sources, destination, kind and `identifier`, declares nothing more, so
  helpers may stage the same files from several places.
- `materialize_host_file(source, destination)` snapshots one absolute host
  toolchain file into a workspace output, preserving its permissions. Analysis
  records its [256-bit Secure Hash Algorithm digest](https://csrc.nist.gov/pubs/fips/180-4/upd1/final)
  and file mode. Execution verifies both before publishing the output through
  bounded streaming buffers. Cache restoration preserves executable permissions.
- `materialize_host_tree(source, destination)` snapshots one absolute host
  directory into a workspace directory output. Analysis and execution verify
  its content, file modes, and symbolic links before the output enters the
  cache. A symbolic link that resolves to a file outside the directory is
  snapshotted as that file, so its contents are part of the verified digest.
  A link to a directory outside it fails analysis.
- `link_path(source, destination)` declares an uncached, relative workspace
  link. The source must exist and is automatically declared as an input.
  Linked contents are not copied into the action cache, while downstream
  actions still hash them when they declare the link as an input. Windows
  hosts require permission to create symbolic links.
- `prepare_path(path, kind = "remove")` and
  `prepare_path(path, kind = "directory")` declare uncached cleanup and
  setup actions for workspace paths.
- `prepare_path(path, kind = "unlink")` removes a non-directory entry on
  Linux and Apple hosts without following symlinks in the workspace path.
- `write_tree_digest(root, output, include_suffixes = [])` writes a
  deterministic digest listing for a workspace tree. The root is
  automatically declared as an input.
- `merge_test_coverage(target, inventory, results, output, partial = False)`
  declares an uncached observation-assembly action. `inventory` is a current
  `struo.test_inventory.v1` file; `results` contains normalized single-unit
  observation files. Every unit must appear exactly once, using its opaque
  case ID. Complete evidence requires passing units, matching collector
  identity, and identical instrumented file and line universes. The action
  preserves zero-hit files separately from positive per-unit evidence. A
  selected run must set `partial = True` and cannot establish a replacement
  checkpoint. Skipped units make evidence incomplete without failing an
  otherwise successful execution. Failed executions remain failed. The total
  input JSON size is bounded to 16 MiB, and filesystem paths must stay inside
  the workspace. Native collection and report conversion belong to target
  kinds, not this action.
- `write_archive(entries, output, sha256_output = None, format = "tar", uncompressed_sha256_output = None)`
  writes a deterministic
  [tar archive](https://www.gnu.org/software/tar/manual/html_node/Standard.html),
  uncompressed by default. Each entry declares a `file`, `directory`,
  recursive `tree`, or `symlink` (with a `target`), its archive path, fixed
  mode, numeric owner and group identifiers, and modification time. When
  requested, `sha256_output` records the
  [Secure Hash Algorithm 256-bit](https://csrc.nist.gov/pubs/fips/180-4/upd1/final)
  digest. With `format = "tar.gz"` the archive is compressed with a gzip header
  that carries no timestamp, name, or operating system, so identical entries
  produce identical bytes on every machine; `sha256_output` then digests the
  compressed bytes and `uncompressed_sha256_output` digests the tar inside.
  With `format = "zip"`, entries use fixed ZIP timestamps, declared UNIX
  permissions and symlink targets. ZIP64 supports individual files larger
  than 4 GiB. ZIP does not preserve numeric ownership or entry modification
  times. `sha256_output` digests the ZIP bytes; `uncompressed_sha256_output`
  is supported only for `tar.gz`. Archive and digest outputs must not overlap
  any source file, source tree, or each other, including through aliases.
  Output files must not be symbolic links.
- `git_acquire(*, url, revision, destination, submodules, cache_only = False)` declares
  immutable source acquisition by a full 40- or 64-character hexadecimal commit
  ID. All arguments are named, and `submodules` must explicitly be `"reject"`,
  `"omit"`, or `"recursive"`. `"omit"` materializes only the parent commit's
  tree and skips gitlink entries without cloning submodules. Recursive acquisition follows each recorded gitlink commit
  and resolves relative submodule URLs against their immediate parent's URL.
  Moving branches do not override recorded commits. An HTTPS parent cannot
  authorize local file access. Missing or ambiguous submodule mappings fail.
  Only anonymous HTTPS and absolute local
  `file://` URLs are supported; credentials, query strings and fragments are
  rejected. Local URLs must use canonical serialized URL spelling. Tags,
  branches are not resolved by this primitive.
  The output is a source tree without repository metadata, preserving ordinary
  executable bits and contained symbolic links. Rejected-policy gitlinks, escaping links,
  unsupported filesystem entries and ambiguous local repository layouts fail.
  Local gitfiles, indirect object stores and existing implicit `.git` suffix
  candidates are unsupported. Destinations cannot overlap source storage or
  traverse symbolic links. Atomic publication preserves an existing destination
  on failure; cached restoration applies the same confinement checks. A retained
  recursive tree records its origins and rejects restoration that would replace
  any local source repository, including through another combined output.
  A tree can replay after a disjoint local origin has been removed. Host Git
  configuration and credential helpers are not consulted. Runtime transfer,
  metadata, entry-count and staging budgets bound acquisition and export.
  `cache_only = True` permits only cached source restoration. A missing result
  or evicted tree fails before reading the origin; it does not change action
  identity. Restore the cached bytes or explicitly allow acquisition to retry.
- `fetch_response(*, url, destination, trust_identity, refresh_identity, max_bytes, git_revision = None, git_object_prefix = False, request_headers = {}, response_headers = [], allow_not_found = False, capture_errors = False, follow_redirects = False, cache_only = False, integrity = None, authorization_env = None, memory_bytes = None)`
  observes one HTTP(S) or absolute local file URL as a declared output tree.
  `memory_bytes` is the memory the fetch reserves while it runs, instead of the
  default action estimate. It decides how many fetches run at once and bounds
  the response to a sixteenth of it, below `max_bytes` when smaller. It is not
  part of the action's identity. Network fetches never hold a CPU slot.
  `git+https://` and `git+file://` observe a Git repository's raw reference
  advertisement, including symbolic references and peeled annotated tags.
  Struo runs a bounded, noninteractive `git ls-remote --symref` with isolated
  configuration, disabled helpers, no redirects and no recursive acquisition.
  With `git_revision`, Struo instead fetches branch and tag history into a
  private bare repository and resolves the supplied commit expression. The body
  contains the full peeled commit ID and a newline. This supports historical
  abbreviated IDs, ancestry expressions and annotated tags. An invalid or
  non-commit expression fails without falling back to HEAD. Expressions are
  limited to 4096 bytes and cannot contain options, path selectors, whitespace
  or control characters. The expression participates in action and retained
  observation identity. Transfer, staging and execution bounds apply to history
  acquisition; repositories exceeding them fail. Toolchain-specific expression
  restrictions and version selection remain in the prelude.
  `git_object_prefix = True` requires `git_revision` to start with 4 to 64
  hexadecimal digits, optionally followed by ancestry or peeling operators.
  The initial prefix must identify exactly one stored object before applying
  those operators. Hexadecimal ref names never substitute for an object prefix.
  The mode participates in action and retained observation identity; its
  default preserves ordinary Git reference lookup.
  Git reference observations reject `allow_not_found`, `integrity` and
  `authorization_env`; private transports are not supported. The prelude owns
  reference interpretation and version selection. A changed branch or tag does
  not change an established observation until `refresh_identity` changes.
  The URL, nonsecret trust-policy identity, explicit refresh identity and byte
  bound participate in cache identity. There is no implicit freshness interval.
  The caller owns trust-policy interpretation and changes the refresh identity
  to request a new observation. Optional `integrity` pins the response bytes
  using the same representation as `download`.
  HTTP(S) requests may declare nonsecret `request_headers`, a dictionary of
  lowercase header names and text values. `response_headers` selects lowercase
  response header names to retain; `response.json` then includes `headers`, a
  dictionary mapping present names to lists of their repeated values in wire
  order. Missing names are omitted. Both selections participate in action and
  retained-observation identity. Declarations and retained metadata are bounded
  to 64 KiB and 128 names or values; names are at most 256 bytes. Common credential
  headers cannot be declared or retained, and request routing or transport
  headers cannot be overridden. Callers must never put secrets in custom headers.
  File and Git sources reject HTTP header options. Protocol interpretation,
  pagination and trust verification remain the caller's responsibility.
  The tree contains raw `body` bytes and `response.json` with `version = 1`
  and `status = "found"`. With `allow_not_found = True`, an HTTP 404 produces
  `status = "not_found"` and an empty body. Other HTTP errors, redirects,
  transport failures and integrity mismatches fail rather than becoming absence.
  With `capture_errors = True`, HTTP 404 and 410 become `not_found`; other
  HTTP failures become `status = "error"`, with `error_kind = "http"`.
  Network failures and timeouts become errors with `error_kind = "transport"`
  or `"timeout"`. Captured HTTP observations include an integer `http_status`
  when a response was received. Non-found bodies are always empty, including
  interrupted transfers. Authentication failures (401, 403 and 407), invalid
  policy, resource limits and integrity failures remain fatal.
  CONNECT proxy refusals and malformed proxy responses also fail; the HTTP
  client does not expose enough status information to retry them safely.
  Filesystem writes remain bounded by the transfer deadline. A stalled write
  fails acquisition without publishing an error observation.
  Independently, `follow_redirects = True` permits at most ten HTTP(S) requests
  in a redirect chain, rejects HTTPS downgrades and credential-bearing targets,
  and strips authorization when the origin changes. Without it, redirects are
  not followed. Both options participate in action and retained-observation
  identity only when enabled, preserving existing default identities. Git
  observations reject these options; local files retain their existing behavior.
  Credentials in URLs and fragments are rejected. `authorization_env` names an
  execution-time authorization header environment variable, never a cache-key
  credential. Callers must partition private observations by trust identity.
  Cached observations restore without contacting the origin. `cache_only = True`
  permits cache restoration but rejects a miss without requesting the source;
  it does not disable configured remote cache access. Missing output trees are
  repaired from retained cache data. An existing observation record remains
  authoritative when its body is unavailable: recover the original blobs or
  change `refresh_identity` explicitly rather than silently refreshing it.
  Concurrent acquisitions establish one authoritative result and restore the
  winning observation before consumers proceed. This requires a cache provider
  with atomic conditional result creation; unsupported providers fail closed.
  The guarantee lasts while the observation record is retained. Streaming, staging and runtime
  byte and deadline budgets bound acquisition. Publication is atomic, and output
  paths cannot traverse symbolic links or overlap local source storage.
- `download(*, urls, destination, integrity, extract = None, strip_components = 0, authorization_env = None, memory_bytes = None)`
  fetches content pinned by `integrity` into a declared output. `memory_bytes`
  is the memory the download reserves instead of the default action estimate;
  it decides how many downloads run at once and bounds an archive's entry
  metadata to a quarter of it. It is not part of the action's identity. `urls` is an
  ordered list of `http://`, `https://`, or absolute `file://` mirrors; a
  missing, unreachable, or mismatching mirror moves on to the next one, and the
  error names every mirror when none serves the pinned bytes. `integrity` is a
  [Subresource Integrity](https://www.w3.org/TR/SRI/) string such as
  `"sha512-<base64>"`, checked against its strongest hash when it lists
  several, or a one-entry dict such as `{"sha256": "<hex>"}`. Distinct
  alternatives for the strongest algorithm are rejected rather than silently
  selecting one. `sha1`,
  `sha256`, `sha384`, and `sha512` are supported. With `extract = None` the
  file is kept byte for byte; `"zip"`, `"tar"`, `"tar.gz"`, `"nar.xz"`, and `"nar"` expand it into
  a directory, dropping the first `strip_components` path components of every
  entry and skipping entries left empty. NAR extraction requires a Unix host,
  a directory root, zero stripped components, and relative symlinks that stay
  inside the output. With `"nar"`, `integrity` pins the uncompressed archive
  instead of the downloaded bytes. Mirrors can then serve it as xz, zstd, or
  uncompressed, and Struo skips a mirror that serves other content. Tar extraction skips hard links,
  keeps symbolic links only inside the destination, and normalizes file modes
  to 0755 or 0644 by their execute bit. The cache key covers the integrity,
  extraction, and destination, never the URLs or the credential, so a pinned
  fetch hits the cache across machines whatever mirrors each one lists.
  `authorization_env` names an environment variable holding the whole
  Authorization header value, read only while the action executes.
  File mirrors must be regular files. Tar headers, extension data, and padding
  share a bounded metadata allowance separate from expanded contents. Archives
  that exceed either allowance fail rather than publishing a partial tree.
  Tar paths, link targets, and GNU long-name extensions are limited to 4096
  bytes before text conversion. HTTP redirects do not send a Referer header,
  so signed URL query parameters do not leak through it.
- `extract_archive(*, source, destination, format, strip_components = 0)`
  extracts a regular workspace file into a cacheable directory output.
  `format` accepts the same archive formats as `download`; `strip_components` removes
  leading entry path components. The source is automatically included in the
  action's inputs, so changed archive bytes invalidate extraction. Sources may
  be generated by earlier actions. For nested archives, first extract the outer
  archive, then pass its inner archive to a second `extract_archive` action.
  Source symlinks, symlink destinations, and destinations overlapping the source
  are rejected, including aliases. Archive and expansion limits match `download`,
  using the source file size to determine the expansion allowance. Archive bytes
  and the expansion allowance reserve staging together; cancellation retains
  admission until filesystem work stops. Invalid archives leave an existing
  destination unchanged. Successful extraction replaces the destination tree.
- `extract_zip(source, destination)` extracts a workspace ZIP file into a declared
  directory output. The archive is a hashed input. Neither path may pass
  through a symbolic link within the workspace. Extraction uses the same
  entry, expansion, and path-safety checks as `download_and_extract`.
- Providers that expose files needed during dependent analysis can return
  `materialize_before_dependent_analysis = True` in their provider dictionary.
  The scheduler restores that target's cached outputs before analyzing consumers.
  These providers cannot also publish early ready outputs.
- `download_file(url, sha256, destination, authorization_env = None)`
  streams checksum-pinned HTTP or HTTPS bytes into a declared regular file
  output without expanding archives. Use it for tools and dependencies that
  can be consumed in their original container. Bytes are downloaded privately
  and verified before replacing the destination; a checksum failure leaves
  the existing output unchanged. The download uses admitted staging and the
  same size, stall and total-download limits as `download_and_extract`, but
  reserves no archive expansion space. Authentication uses an optional
  environment-variable name whose value is read only during execution and
  excluded from declarations, cache keys, logs and evidence.
- `download_and_extract(url, sha256, destination, authorization_env = None)`
  is `download` with one URL, a sha256 pin, and `extract = "zip"`. It
  streams a checksum-pinned [ZIP archive](https://www.loc.gov/preservation/digital/formats/fdd/fdd000354.shtml)
  into a declared directory output. An optional environment-variable name
  provides a web Authorization header only while the action executes, so its
  value is excluded from action declarations, cache keys, logs, and evidence.
  Runtime policy defaults to a 4 GiB downloaded archive and one million entries.
  Expanded regular-file data is capped at 4 GiB, or 64 times the declared download
  length when that is smaller. Symlinks and directories have separate metadata
  and entry-count limits; this is not a hard filesystem-space ceiling. Highly compressible archives exceeding this bound are
  refused. Archive bytes and the expansion bound are reserved together, so small
  known-length downloads can run concurrently without an extraction admission
  cycle. Unknown-length downloads reserve the full worst case and can serialize.
  Downloads share admitted staging, have a
  30-second progress-stall bound, and must finish within 30 minutes, including
  staging waits and private archive writes. Checksum validation and extraction
  follow download completion; extraction retains admission until its physical
  filesystem work ends rather than being treated as cancellable.
  ZIP metadata is checked before decoder allocation. Multi-disk archives,
  prefixed data, trailing bytes, inconsistent ZIP64 records and excessive
  metadata are refused. Embedded end records with excessive entry counts may
  also be refused to prevent decoder fallback from bypassing the limits.
- `toml_decode(src)`, `yaml_decode(src)` and `json_decode(src)` decode data
  into Starlark values. `toml_decode(src, capture_errors = True)` returns
  `{"value": decoded, "error": None}` on success and
  `{"value": None, "error": message}` for invalid TOML. The default still fails
  evaluation on invalid TOML. TOML source is limited to 16 MiB, and exceeding
  that limit fails evaluation even with error capture enabled.
  `yaml_decode(src, capture_errors = True)` returns the same envelope for YAML.
  `yaml_decode(src, mapping_entries = True)` requires a root mapping and returns
  its entries as `[[key, value], ...]` in source order. Keys retain the default
  scalar-to-string conversion; nested values retain the default decoding.
  Duplicate and colliding keys, invalid input and alias-expansion limits follow
  the same policies as default YAML decoding. Both options can be combined;
  error capture wraps the ordered entry list on success.
  `hcl_decode(src)` decodes HCL into Starlark values, returning `None` for invalid
  HCL. It leaves expressions as interpolation strings rather than evaluating them.
  HCL source is limited to 16 MiB; exceeding that limit fails evaluation.
  `json_decode(src, trailing_commas = True)` accepts
  trailing commas after values, not missing values. Add `comments = True` to
  accept `//` line comments and `/* ... */` block comments outside strings.
  Both options default to false and can be combined. Comment markers inside
  quoted values remain literal; unterminated block comments are parse errors.
  Comment-enabled decoding accepts at most 16 MiB of original UTF-8 source,
  including comments. With `capture_errors = True`,
  JSON decoding returns `{"value": decoded, "error": None}` on success and
  `{"value": None, "error": message}` on a parse error. A successful JSON null
  has both fields set to None. Without this option parse errors fail evaluation.
  With `report_duplicates = True`, the result is an envelope with `value` and
  `duplicates`, plus `error` when error capture is enabled. Each duplicate has
  `path`, an array of containing object keys and array indices, and `key`, the
  repeated decoded member name, plus `previous` and `value` for both member
  values. The decoded result retains normal last-member-wins semantics; the
  caller decides which objects prohibit duplicates and validates overwritten
  value types. Reporting accepts at most 16 MiB of source, 32768 duplicate
  records and 16 MiB of serialized metadata, charged before copying values.
  Captured parse failures return an empty duplicate list rather than partial metadata.
  With `report_order = True`, the same envelope also contains `object_keys`, a
  dictionary from JSON Pointer paths to the member names encountered in source
  order. The root path is `""`; `~` and `/` in names escape as `~0` and `~1`,
  and array indices are decimal path components. Repeated names remain in the
  list; use duplicate reporting to reject ambiguity. For repeated object paths,
  the last encountered object supplies its list. This is source metadata, not
  a change to decoded dictionary ordering or canonical serialization. Order
  reporting accepts at most 32768 object/member records and shares the 16 MiB
  source and serialized metadata bounds. Captured parse failures return an
  empty `object_keys` dictionary instead of partial order metadata.
  Resource-limit failures always fail evaluation, even with `capture_errors = True`,
  so a resolver cannot mistake exhausted analysis resources for an invalid candidate.
  YAML scalar mapping keys become strings; keys that collide after conversion fail.
- `json_encode(value)` encodes Starlark scalars (`None`, `bool`, `int`,
  `string`), lists, and string-keyed dicts into compact deterministic JSON with
  sorted object keys. Non-JSON values and nesting deeper than 128 levels fail
  evaluation.
- `freeze(value)` returns an immutable frozen copy of a Starlark data value
  (scalars, lists, tuples, and dicts) that stays a standard Starlark value.
  Already-frozen subtrees are reused in place, shared DAG nodes are frozen
  once, and cycles or excessive nesting fail evaluation. `defer_graph`
  arguments remain independent mutable snapshots, including when their
  source is frozen.
- `select_lines(text, key = None, needles = None, max_lines = None, max_line_chars = None)`
  splits newline-delimited text in Rust after stripping a single trailing
  newline and returns `{"lines": [...], "total_lines": int, "exceeded_lines": bool, "exceeded_line_chars": bool}`.
  When `key` is set, `text` is a string-valued dict and `text[key]` is scanned
  directly.
  `lines` contains only non-blank lines that include at least one substring from
  `needles`, or every non-blank line when `needles` is `None`. When `max_lines`
  or `max_line_chars` is set, every line is checked before filtering so line
  count and per-line character limits apply to the full input; if either limit
  is exceeded, `lines` is returned empty.
- `xml_decode(text, preserve_comments = False)` decodes UTF-8 XML 1.0 into a record with qualified
  `name`, an `attributes` dictionary, immediate `text`, and ordered `children`.
  Child text is not included in its parent's text, and mixed-content positions
  are not retained. With `preserve_comments = True`, each element also has an
  ordered `comments` list of its immediate comments, sharing the decoded-content
  budget. Comments outside the root are not retained. Numeric and predefined
  XML entities and CDATA are supported.
  Literal line endings normalize to LF; literal attribute whitespace becomes
  spaces, while numeric references preserve the referenced character.
  ASCII-only source may also declare US-ASCII, ISO-8859-1, latin1 or
  windows-1252, case-insensitively. These declarations do not transcode bytes:
  non-ASCII source with those declarations fails, including a UTF-8 BOM.
  Numeric character references can still produce non-ASCII decoded text.
  DTDs, external or unknown entities, invalid namespace bindings, XML 1.1 and
  other encoding declarations fail. Namespace declarations containing entity
  references or literal tabs or line endings are not supported.
  Limits are 4 MiB of source, 64 element levels, 32,768 elements, 128 active
  namespace bindings, and 2 MiB of decoded text and attribute values combined.
  Expanded attribute names have a cumulative 16 MiB processing budget, charging
  namespace URI and local-name bytes before duplicate-name checking.
- `url_normalize(text)` parses an absolute URL and returns its standard
  serialization using WHATWG URL semantics. HTTP(S) host case, default ports
  and dot segments normalize; query ordering, fragments and escaped separators
  remain URL components, not decoded dependency identities. Non-special schemes
  follow their own URL rules, so their host case and explicit ports may remain.
  Relative URLs and invalid hosts or ports fail. With `capture_errors = True`,
  it returns `{"value": normalized_url, "error": None}` on success or
  `{"value": None, "error": message}` on a parse error instead of failing.
  This pure codec does not fetch
  URLs or apply ecosystem-specific source naming rules.
- `percent_decode(text)` decodes percent-encoded UTF-8 once. Literal `+`
  characters and malformed percent escapes stay unchanged; invalid decoded
  UTF-8 fails instead of inserting replacement characters.
- `form_urlencode(pairs)` encodes ordered string pairs as an
  `application/x-www-form-urlencoded` body, preserving duplicate names.
  Spaces become `+`; literal plus signs become `%2B`.
  `form_urldecode(text)` returns ordered two-string lists, preserving duplicate
  names and empty values. It decodes `+` as a space, preserves malformed
  percent escapes, skips empty separators, and rejects invalid decoded UTF-8.
  Set `lossy = True` explicitly to replace invalid decoded UTF-8 with U+FFFD.
- `unicode_normalize(text, form = "NFC")` normalizes Unicode using `NFC`,
  `NFD`, `NFKC`, or `NFKD`. Other forms fail.
- `unicode_is_xid(text, position = "start")` checks Unicode 17 XID_Start
  or, with `position = "continue"`, XID_Continue. Supply exactly one Unicode
  scalar. Empty strings, multiple scalars and other positions fail. Language
  exceptions, such as allowing an underscore initially, belong in the caller.
- `content_digest(text, algorithm, input_encoding = "utf8", output_encoding = "hex")` hashes the decoded
  input bytes and returns lowercase hexadecimal by default. Use
  `output_encoding = "base64"` for standard padded Base64 of the raw digest,
  not of its hexadecimal text. Supported algorithms are `sha1`, `sha256`, `sha384`,
  `sha512`, `blake3`, and `xxh3_64`. XXH3 uses the unseeded 64-bit variant;
  hexadecimal and Base64 encode its eight bytes in big-endian order.
  `output_encoding = "decimal"` is available only for `xxh3_64` and returns
  its unsigned integer as decimal text. XXH3 is noncryptographic and must not
  authenticate content. Input encoding is `utf8`, `utf16le` (without a byte
  order mark), or `hex` (strict hexadecimal byte pairs). Invalid encodings
  fail. This pure function performs no file reads or Unicode
  normalization. Use `unicode_normalize` first when a format requires it.
- `plist_decode(src, format = "xml")` decodes a property list into Starlark
  values. `format = "openstep"` reads the old-style ASCII format, the one
  Xcode project files use, with comments, quoted and unquoted strings, `\U`
  escapes and `<hex>` data. Every scalar in that format is a string, so `1`
  and `"1"` both decode to `"1"`. Octal escapes above `\177`, which name
  NeXTSTEP characters, fail. Dates become RFC 3339 strings and data becomes
  base64 strings. Malformed documents fail with their line number, and
  documents nested more than 256 levels deep fail.
  `plist_encode(value)` encodes dictionaries with string keys, lists, tuples,
  strings, integers, floats, and booleans as an XML property list, keeping
  dictionary insertion order. Any other value fails, so data and date values
  read by `plist_decode` are written back as strings.

Portable file actions derive their cache keys from their operation and consumed
inputs, not from unrelated actions declared earlier by the same target. Copy,
link, tree-digest, and archive actions infer their direct source inputs. Use the
`inputs` argument for additional paths that influence the operation. Portable
actions still execute in declaration order, and Struo hashes generated inputs
directly. Blocking file operations and output capture own their scheduling
reservations until the work stops, even when the caller is cancelled. A cancelled
observer does not publish a completed action-cache entry for partial work.

Use these primitives to express resolver commands, source filtering, file
formats, tool selection, compiler flags, provider conventions, and action
layout.

### Isolated supplied-source evaluation

`starlark_loads(source, keyword_only_arguments = False, top_level_statements = False)`
parses supplied source and returns its literal load
identifiers in source order, preserving duplicate occurrences. Escapes in string
literals are decoded by the parser. Comments and strings resembling load
statements are ignored. This function does not evaluate code, load modules, or
access files. Invalid syntax fails. Limits are 1 MiB of source and 16,384 load
occurrences; parsing reserves 64 MiB from the analysis memory budget.

`evaluate_starlark(source, bindings = {...}, exports = [...], modules = {...}, load_aliases = {...},
preamble = "", module_preamble = "", capture_errors = False, recording = False, api = "",
limits = {...}, keyword_only_arguments = False, top_level_statements = False)`
evaluates supplied Starlark text without ambient file, process, network or action
verbs. Bindings and exported values must be JSON-compatible. Every load
must be supplied explicitly in `modules`, keyed by its load identifier. Root
bindings and `preamble` remain root-local; `module_preamble` supplies source-defined
APIs to loaded modules. Outer functions cannot be injected into this evaluator.
Optional `load_aliases` maps each source ID to a dictionary from literal load
identifiers to supplied module IDs. The root source ID is `<source>`; other
source IDs are keys in `modules`. Lookup is exact, with no path interpretation.
Aliases preserve canonical module identity and freezing. Unknown source or
destination IDs fail. There are at most 65 source maps and 16,384 aliases,
charged to the shared input-conversion budget.

By default, the result maps requested export names to their values. With
`recording = True`, source code can call `record_intent(value)` and
`recorded_intents(match_fields = None)`; the result becomes `{exports: {...}, records: [...]}`.
Passing a string-keyed dict to `match_fields` filters recorded dict entries in
Rust by exact top-level field equality without copying non-matching records into
the Starlark heap.
The recording sink belongs to one invocation, including calls from frozen loaded
functions. With `capture_errors = True`, the result also contains `error`, either
`None` or a bounded runtime-error string, and retains only exports and records
created before that error. A runtime failure while evaluating a supplied loaded
module returns empty root exports and prior invocation records; the root does
not run. Parse, load, scope, stack, resource, invalid-recording
and output-conversion failures remain fatal.

Three verbs are available only inside the isolated evaluator:

- `opaque_record(fields)` copies a string-keyed field map into a record with
  readonly named attributes and identity equality. Equal-looking records remain
  distinct. Nested values follow ordinary Starlark mutability and module-freezing
  semantics. There are at most 256 fields.
- `opaque_lookup(values)` copies a string-keyed map into a readonly lookup with
  indexing, membership and `get(key, default = None)`. It is always truthy and
  has identity equality, but supports neither iteration nor length queries.
  Nested values follow ordinary module freezing. There are at most 256 entries,
  with keys bounded to 1,024 UTF-8 bytes.
- `invocation_proxy(fields, handler, on_export = None)` adds dynamic member calls to readonly
  explicit fields. `proxy.name(*args, **kwargs)` calls the source-defined inner
  `handler("name", args, kwargs)` when `name` is not an explicit field. Loaded
  frozen handlers are supported; native handlers and outer callable injection
  are rejected. There are at most 256 explicit fields and 256 combined call
  arguments; field, member and keyword names are bounded to 1,024 UTF-8 bytes.
  Optional source-defined `on_export(binding_name)` receives Starlark module-level
  assignment notifications before each binding is stored. Its return value is
  ignored. Aliases and repeated assignments notify separately; local variables,
  container contents and imports do not. Explicit module-level rebinding of an
  imported proxy does notify. Frozen callbacks remain usable in the current
  isolated evaluation. The caller owns source identity and canonical-name policy;
  this notification does not infer either. Export names have the same 1,024-byte
  bound, and notifications consume the shared invocation budget.

`api` is source for a shared API module. It is evaluated once, before any other
module, with the root bindings. Its public top-level names become globals of the
root and of every supplied module, so a value such as a provider keeps one
identity everywhere. It cannot load other modules.

`limits` raises the default budgets for one invocation, up to fixed ceilings:
`source_bytes` (default 1 MiB, at most 64 MiB), `modules` (64, at most 16,384),
`heap_bytes` (16 MiB, at most 4 GiB), `ticks` (1,000,000, at most 100 billion)
and `json_bytes` (1 MiB, at most 512 MiB). Unknown names fail. The memory
reservation grows with the requested budgets. `keyword_only_arguments = True`
accepts `def f(*, name)` parameters in every supplied module, and
`top_level_statements = True` accepts top-level `if` and `for` statements.
Supplied modules also have `json` (`encode`, `decode`) and `set(...)`.

These verbs are also available inside the isolated evaluator:

- `api_callable(handler, data = None, on_export = None)` returns a callable value.
  Calls run the source-defined `handler(args, kwargs)`. Module-level assignment
  calls `on_export(binding_name)`. Values compare equal only to themselves and
  stay hashable after freezing.
- `api_record(fields = {...}, items = None, data = None, identity = None, text = None,
  operators = False, truthy = True, structural_equality = False)` returns a
  readonly record. `fields` supplies attributes, `items` supplies indexing and
  membership, `identity` defines equality, hashing and ordering, `text` defines
  `str` and `repr`, `truthy` controls boolean conversion, and
  `structural_equality` compares records without identity by their data and
  fields. Records without identity or structural equality compare equal only to
  themselves and are not hashable. With `operators`, `+` and `|` return a record
  whose data is `{"operator", "operands"}` instead of combining values.
- `api_data(value)` returns the hidden data of an `api_callable` or `api_record`,
  and `None` for any other value.
- `api_callable_parameters(value)` inspects a Starlark callable and returns
  `{"names": [...], "has_kwargs": bool}` listing its named parameters and
  whether it accepts `**kwargs`, or `None` when `value` is not inspectable as a
  callable.
- `evaluation_stack()` returns `{module, frames}`: the source ID being evaluated
  and the source IDs of the active call frames, outermost first. The shared API
  module's ID is `<api>`.
- `loaded_symbol(module, name)` returns a top-level binding of a supplied module
  that this invocation already evaluated, including underscore-prefixed names, or
  `None` when the module does not define it. Modules that have not been evaluated
  fail.

Records, lookups, proxies and bound members cannot be exported or recorded as JSON.
Extract their JSON-compatible fields or results explicitly. Allocation and calls
consume the shared invocation budget. Evaluation is bounded to 1 MiB of source,
64 modules with load depth 32, 256 requested exports, 1 MiB of converted JSON,
65,536 JSON nodes, JSON depth 64, one million evaluation ticks and 16 MiB of
accounted evaluator allocation. It reserves 64 MiB from analysis admission and
fails rather than waiting while enclosing analysis holds resources. These are
in-process execution limits, not an operating-system sandbox for hostile code.

## Actions

Native adapters can use the Apple kinds' `prebuild_actions`,
`prepackage_actions`, and `postbuild_actions` attributes for ordered serialized
script declarations. Preparation actions precede compilation or resource
processing. Pre-package actions run after linking but before resource processing.
Shell script records execute in the workspace so absolute native settings and
in-place product edits agree with the declared output locations. Their caching
still depends on complete input and output declarations; it does not imply
filesystem isolation.
They can generate resource files and declared resource-bundle trees. Post-build
actions follow product assembly and precede final signing. Records carry a
shell or argument list, environment, workspace-relative inputs and outputs,
working directory, and an explicit cacheability decision. Native Xcode
records also retain their phase identifier and original build directory so
the target kind can map environment values and paths to the configured
execution directory. Scripts without complete declarations must bypass the
cache. After an untracked product script, the bundle tree is captured again
so later actions consume modified and newly created files and respect deletions.
A replaced output tree supersedes earlier records for its children. Stale
top-level signatures are removed before these scripts; final
signing and subsequent scripts consume the updated tree.
Native records may carry `unresolved_file_lists` to retain bootstrap-dependent
phases during import; executing such a record fails until those settings resolve.
Tool records can select `momc`, `intentbuilderc`, or `xcstringstool` through
`tool`, with an `args` list, declared `inputs` and `outputs`, and `cacheable`.
The Apple target kind resolves the tool from the selected Xcode installation
and includes its identity in the action's cache key.

`run_action` accepts:

- `argv`: command and arguments as strings or `cmd_args` fragments.
- `inputs`: workspace-relative files and directories hashed into the
  action digest, as a transitive set or a list of strings and transitive sets.
- `outputs`: workspace-relative outputs the action must produce. Struo creates
  their parent directories. If a previous action version left a file where a
  managed output now requires a directory, Struo replaces the stale file.
  Later directory outputs supersede older child records. Later child outputs
  override earlier directory snapshots during restoration.
- `clean_paths`: workspace-relative paths to remove before a fresh
  command execution. Cache hits restore outputs without running the
  command. In an input sandbox, cleanup affects only staged copies, never
  the source workspace. Setup cannot traverse staged symlink ancestors.
- `create_dirs`: workspace-relative directories to create before a fresh
  command execution. Existing sibling contents are not read, captured or
  added to the command's inputs or outputs. With local input sandboxes or
  Docker provider execution, directory setup applies inside the worker after
  input staging. Explicit argument files are restored after cleanup. It does not
  copy coordinator scratch contents as implicit inputs or mutate
  coordinator-only setup paths. Other
  remote adapters currently reject nonempty command directory setup.
- `cwd`: workspace-relative directory to run the command in. Defaults to
  the workspace root when omitted or `None`.
- `env`: string environment variables.
- `resources`: optional keyword-only dictionary of per-action resource estimates.
  Omitted, `None`, and `{}` keep the defaults: one CPU slot, the pool's
  undeclared memory estimate (normally 250 MiB), and no named slots. The only
  accepted keys are `cpu_slots` (positive integer), `memory_bytes` (nonnegative
  integer bytes, with `0` selecting the undeclared estimate), and `slots`
  (dictionary of string names to nonnegative integer counts). A zero named-slot
  count removes that requirement. CPU and named-slot counts must fit the host's
  unsigned pointer width; memory bytes must fit an unsigned 64-bit integer.
  Booleans, floats, strings, negative values, unknown keys, and invalid dictionary
  shapes fail analysis. For example,
  `resources = {"cpu_slots": 1, "memory_bytes": 2 * 1024 * 1024 * 1024, "slots": {"device": 1}}`.
  A named slot stands for a host resource such as a device or simulator: two
  actions that name the same slot never run at the same time, even in separate
  Struo processes run by the same user, such as the parallel batches of
  `struo test`.
  These are admission estimates, not guaranteed minimums: Struo clamps requests
  to the available host pool budget. Built-in compiler target kinds declare
  their own estimates, including 4 GiB for Swift compilation, 2 GiB for Rust
  compilation and build scripts, 1 GiB for C-family compilation, 512 MiB
  for native archiving, and 8 CPU slots with 4 GiB for a Mix project compile.
  Larger projects may need target-kind-specific estimates. On Tuist remote
  execution, an action that declares more than two CPU slots or 4 GiB runs in
  the smallest worker VM that holds both, up to the largest the account's
  limits allow; other actions run in the default VM.
- `sandbox`: local filesystem sandbox policy. `off` uses the current
  workspace view. `inputs` runs in an action-private workspace view
  populated from declared inputs and moves declared outputs back after
  a successful command. `copied-inputs` provides the same isolation but
  materializes private input copies for tools that cannot consume symbolic
  links. Both isolated modes create parent directories for declared outputs
  inside the private workspace. Use `struo query validate-actions` to run an
  uncached contract investigation that checks created, modified, and deleted
  paths and returns structured repairs. On Linux (x86-64 and arm64) and macOS
  it also traces reads and reports each undeclared workspace file the action
  read.
  `read-only-workspace` instead preserves original absolute paths while denying
  writes outside fresh private scratch. It requires `cacheable = False`,
  `network = "deny"` or `network = "bind-only"`, explicit environment, and local execution.
  `bind-only` permits IP socket creation and binding but not listening, connections
  or traffic. It is rejected with other sandbox modes and remote execution.
  Declared outputs must live under `.struo/out/`. The child receives `stdout`
  and `stderr` as pipes; Struo publishes their literal bytes after execution,
  rejecting symbolic-link ancestors. Other outputs are read from the same
  workspace-relative paths beneath private scratch and published only for an
  accepted exit code. Files must be regular, singly linked and mode 0644 or
  0755; directories must be mode 0755. Symlinks and special files fail closed.
  Pipe destinations must not overlap other outputs. Private filesystem output
  imports are bounded by transfer staging, metadata, entry-count and byte limits.
  Input staging, filesystem
  setup, argument files, intermediate outputs and access auditing cannot be
  combined with this policy. `TMPDIR`, `TMP` and `TEMP` name private scratch;
  an omitted `HOME` defaults there. No ambient environment is inherited.
  Linux requires bubblewrap, Landlock and supported seccomp enforcement;
  unsupported hosts fail closed. Ubuntu hosts enforcing unprivileged user
  namespace restrictions also require the packaged `bwrap-userns-restrict`
  AppArmor profile to be loaded. That profile grants bubblewrap namespace
  setup verbs and denies verbs to its executed children;
  host-wide namespace restrictions need not be disabled.
  The macOS implementation uses Seatbelt.
  This policy also denies external IPC that could delegate writes, so tools
  requiring an external service or unsupported system operations fail rather
  than falling back to an unconfined command.
- `private_path(path)` returns a symbolic path beneath a confined command's
  fresh writable scratch root. `path` must be workspace-relative without parent
  traversal; an empty path names the root. Use it in `run_action` argv,
  environment values or `cwd` with `sandbox = "read-only-workspace"`, or in
  `host_command` with `read_only_workspace = True`. Struo expands it only when
  launching that command; it is not a stable host path or an observed input.
  `private_artifact_outputs = True` also accepts `private_path(output)` as
  a whole non-executable argument for a bounded file selected by a following
  `expand_actions(read_artifacts = ...)`. This mode keeps the workspace and
  working directory writable and unchanged. It requires an uncached local
  command with sandbox off, unrestricted network, `success_exit_codes = [0]`,
  and no intermediate outputs, argument files or inherited environment.
  The only other outputs may be declared non-overlapping stream redirects.
  On success, Struo captures the report from fresh private staging, installs
  it, and makes its captured bytes available to the planner. A failed command
  can still leave workspace side effects and redirected diagnostics; this is
  not a sandbox. Other command modes reject the marker. For a declared output, pass
  `private_path(output)` so the child writes the mirrored path that Struo
  imports after successful execution. Private `cwd` and declared output parent
  directories are created before execution. Arbitrary executable metadata
  remains uncached and does not establish complete ambient-read authority.
- `private_empty_file()` returns the symbolic path of an empty regular file
  freshly created inside each confined invocation. It follows the same command
  restrictions as `private_path`. The file is not a workspace output and cannot
  restore or truncate a linked workspace file. Private paths beginning with
  `.struo-` are reserved for invocation setup.
- `track_reads`: `False` by default. With `sandbox = "read-only-workspace"`,
  `True` records every path the command reads, probes, lists or executes,
  including paths it looked for and did not find. After a successful run,
  Struo describes each path as the host has it then: whether it exists, a
  link's target, a file or directory's kind and mode, a read or executed
  file's content digest, a probed file's size and a listed directory's
  entries. A query that replays a deferred graph checks each of those again,
  so the uncached action's result can serve as replay evidence without the
  query running it. Paths under the workspace `.struo` directory and the
  action's own outputs are left out. The record is complete only on Linux
  (x86-64 and arm64), where the command runs under Struo's ptrace tracer; on
  other hosts, or when a path cannot be described this way, the action runs
  as before and its result does not count as replay evidence. Other sandbox
  modes reject the flag.
- `untracked_entries`: with `track_reads = True`, an optional list of plain
  directory entry names, such as `["_build"]`, that the command's answer does
  not depend on. Directory listings in its record leave those names out, so
  one appearing or disappearing later does not invalidate replay. Reads and
  probes of paths beneath them are still recorded.
- `timeout_ms`: optional positive integer execution deadline in milliseconds.
  Applies to both cacheable and uncacheable commands, including output draining.
  Omit it for no action deadline. It does not bound time waiting for scheduler
  admission. Cleanup terminates the supervised process group; detached processes
  and uninterruptible operating-system waits are not a strict wall-clock guarantee.
- `success_exit_codes`: integer list whose members mean the command completed
  and its declared outputs are valid. Defaults to `[0]`. Use this for tools
  that report valid findings with a nonzero process code. Accepted codes are
  normalized to success. If the list excludes `0`, a process exiting with `0`
  fails instead of being cached as successful. After upgrading, actions whose
  list excludes `0` run once more instead of reusing earlier results. Policies
  including `0` keep their action-cache keys.
- `cacheable`: `True` by default. Set `False` for interactive or local
  side-effect actions. Uncacheable commands that run directly in the workspace
  (`sandbox = "off"`, without network denial) record directory and symlink outputs
  as fingerprints, not restorable contents. So do uncacheable local commands
  with an input sandbox or network denial when the action sets `intermediate`.
  Keep these outputs unchanged until their consumers finish. If an output needs
  restoration after cleanup or replacement, Struo refuses rather than installing
  its fingerprint as file contents. Make the producer cacheable, or use an input
  sandbox without `intermediate`, when consumers need restorable outputs.
  Consumers of these fingerprint-only outputs execute afresh, even when their
  own `cacheable` setting is `True`, because older cached results may contain
  fingerprint text instead of the original contents. This also applies to
  implicit same-target inputs through `depends_on_prior_actions`. Fresh results
  still use normal cache publication; ordinary file and restorable artifact
  inputs retain cache reuse. A raw file with bytes exactly equal to an earlier
  fingerprint at the same path cannot be restored during that invocation.
- `inherit_parent_env`: `False` by default. Set `True` only on an
  unsandboxed local run action that should behave like a command
  launched from the user's development shell. Explicit `env` values take
  precedence. Cacheable actions capture the effective UTF-8 environment when
  preparing execution and include it in cache identity. Environment values are
  not stored in the derived graph. Targets containing these actions revisit
  action preparation on each invocation rather than reusing a whole-target
  outcome, so caller environment changes cannot bypass cache-key validation.
- `depends_on_prior_actions`: `True` by default. When true, each action key
  includes prior actions declared by the same target and acts as an ordering
  barrier. With `False`, declared input and output paths determine ordering;
  every consumed generated file must be listed in `inputs`. On a cache miss,
  unrelated cached outputs remain deferred until an ordered action or a requested
  output needs them. Declared filesystem changes that overlap cached outputs,
  including uncertain path aliases, retain conservative restoration before
  execution. This does not change action keys.
  Built-in Rust crate compilation uses this content-based mode: its declared
  inputs include its own build-script output directory and stdout directives,
  plus dependency-generated directories and directives. Rust providers carry
  generated output directories in `transitive_build_script_inputs`, not the
  source files that produced them, so downstream linking and build scripts
  consuming dependency metadata hash and materialize those generated files.
- `ready_outputs`: optional list of early-output declarations, each with
  `path`, `stream` (`"stdout"` or `"stderr"`), and `event` (a nonempty string map).
  The path must also be in `outputs`. A newline-delimited JSON object on the
  selected stream announces readiness when all event fields match exactly.
  Lines over 64 KiB and malformed JSON are ignored. Streams cannot be redirected
  when observed this way. Missing notifications fall back to normal completion.
  Optional `rendered_field` selects a string field to display from JSON objects
  on that stream instead of raw JSON; objects without that field are control
  events and are hidden. Non-JSON output remains visible. Captured streams stay
  unmodified in the cache, and failure messages apply the same projection.
  The announced path must be an immutable regular file, not an intermediate
  output, and must not overlap another action's writes or cleanup. Producers with
  `ready_outputs` cannot contain deferred action expansion, and expansions cannot
  declare early outputs. Do not change its bytes after notification. Struo captures
  and hashes the file before releasing consumers, then checks its digest again
  at producer completion.
  Early readiness is not action success: the producer retains its resource
  reservation and output ownership until it finishes, and a producer failure
  still fails the build. Cacheable local commands with `sandbox = "off"` can
  publish early; sandboxed commands, remote execution and cache hits use the
  completion barrier.
  Readiness does not replace declared inputs or change content-based cache keys.
  Targets analyzed against incomplete dependencies, and their transitive
  consumers, do not reuse or record a whole-target outcome; their individual
  actions retain normal cache lookup.

  Built-in Rust libraries on Unix emit metadata and link output from one rustc
  invocation. Library consumers use metadata when available, while linking,
  procedural macros and build scripts still require full artifacts. Rust providers
  expose the optional metadata path as `rmeta` and its dependency closure as
  `transitive_metadata`; consumers fall back to `rlib` and `transitive_rlibs`
  when metadata is unavailable. Rust crate providers now return `transitive_set`
  values for `transitive_metadata`, `transitive_rlibs` and `transitive_sources`.
  Pass these sets directly to other sets. If your module iterates or indexes
  these fields, call `.to_list()` first. Built-in Rust consumers also accept
  lists from older providers. Registry source materialization and Windows
  retain the full-artifact producer barrier.
  Explicit diagnostic-format or color flags also retain that barrier rather than
  overriding the requested diagnostics.
  Incremental compiler state is opt-in through workspace-local execution state.
  Workspace-private producers publish readiness notifications the same way, so
  stateful libraries still release metadata to their consumers before codegen
  finishes. The build fails if the producer then fails, fails input validation,
  or publishes different bytes for an announced output. Outputs that
  `local_execution_state` copies from its `outputs` map after the command exits
  cannot be ready outputs. Results of private producers and their transitive
  consumers stay private to that workspace.
- `intermediate`: `False` by default. Set `True` on an action whose outputs only
  later actions of the same target read, such as a step that feeds the next
  one. When the action is a cache hit, its outputs stay in the cache instead of
  being written to disk at the end of the target, and are restored only when a
  later action that reads them has to run. When an uncacheable action with an
  input sandbox sets it, Struo records directory and symlink outputs as
  fingerprints instead of storing their contents in the cache, as described
  under `cacheable`.
- `read_only_outputs`: `False` by default. Set `True` when nothing writes into
  the action's outputs once it finishes, such as successive snapshots that a
  tool always replaces as a whole. After a target's outputs are on disk, Struo
  hard links identical files of 64 KiB or more among its read-only outputs to
  one copy, so outputs that repeat each other take the disk space of one. A
  tool that later wrote into such a file in place would change every output
  sharing it. The setting does not change the action's cache key.
- `input_discovery`: optional keyword-only dict for a command that reports
  which files it read, as compilers do with a depfile. Its keys:
  - `depfile`: a workspace path the command writes in Make dependency syntax.
    Struo removes it before the command runs and does not cache it.
  - `record`: a workspace path, not one of `outputs`, where Struo writes what
    the command read. It is cached as an extra output of the action.
  - `candidates`: inputs the command may or may not read, such as a package's
    whole directory.

  When the action runs locally without a sandbox, the candidates leave its
  cache key. After a run, Struo records the digest of every workspace file the
  depfile names, inside the candidates or not, or of every candidate when the
  command wrote no depfile. A cached result is reused only while each recorded
  file still has its recorded digest. Struo keeps the results of the last
  eight runs that read different contents, so reverting an edit reuses the
  result from before it. Files outside the workspace and under `.struo/` are not recorded. Under a sandbox
  or remote execution, the option is ignored and every input stays in the key.
  `struo query affected-tests` reads declared inputs only, so declare a file
  that tests should be selected for even when the command reports it.
- `toolchain_identity`: optional string folded into the action digest.
- `identifier`: stable diagnostic label.
- `display_name`: optional human-readable name, such as `Compile main.c` or
  `Link application`. This keyword-only presentation field does not replace
  `identifier` or change the action's cache key. Do not include secrets,
  command arguments, or absolute host paths in names. Control characters are
  normalized to spaces to keep names on one line.
- `source_files`: optional keyword-only list of repository-relative file paths
  associated with the action. One file uses a one-element list; an action
  operating on several files can list each one. Omitted or `None` means no
  source links. Paths use forward slashes and cannot contain absolute paths,
  drive prefixes, backslashes, empty segments, `.` or `..` segments, or control
  characters. These are links, not additional inputs or outputs.

All executable action primitives, including portable file actions, accept
`display_name`, `source_files`, and `presentation` as optional keyword arguments. Portable file
operations supply readable default names when no name is given. Bundled target
kinds give compilation, linking, testing, packaging, and setup work descriptive
names. Use `source_files = _action_source_files(paths)` to supply a descriptor
of workspace source paths. Struo resolves this presentation-only descriptor
while collecting action metadata, memoizing file selection and repository
mapping without adding execution observations or invalidating cached builds.
It excludes directories, generated `.struo` paths, absolute host files, and
nonportable repository paths. Entries must be strings. It maps files relative
to the nearest Git checkout, including worktrees, and honors an explicit
`GIT_WORK_TREE`. Without a checkout, paths remain workspace-relative.

```python
run_action(
    argv = [compiler, "-c", "src/main.c", "-o", object_file],
    inputs = ["src/main.c", "include/api.h"],
    outputs = [object_file],
    identifier = "compile-main",
    display_name = "Compile main.c",
    source_files = ["src/main.c"],
)
```

The optional `presentation` record describes ecosystem-native context without
changing execution or cache identity:

```python
presentation = _action_metadata(
    package = _action_package("custom", "library", version = "1.2", origin = "registry"),
    platforms = [_action_platform("custom", "native-target", label = "Target platform")],
    context = [_action_context("custom.mode", "release", label = "Release")],
)
```

A package may contain `ecosystem`, `name`, `version`, `revision`, `digest`, and
`origin`. A platform has a stable `scheme` and `id`, an optional display `label`,
and optional `usage` (`product` or `build-tool`). A context entry has a stable
namespaced `key` and `value`, and an optional display `label`. All fields default
to empty; omit irrelevant concepts. Declared output platforms are not execution
worker placement. Versions, VCS revisions, content digests, SDK levels, and
compiler versions are separate concepts. Never copy raw environment maps,
credentials, authenticated URLs, or host paths into presentation.

Struo retains at most eight platforms and eight context entries, with at most
2048 bytes of string data in total. Names are bounded to 128 bytes, namespace
keys to 64 bytes, identifiers and values to 256 bytes, and display labels to
128 bytes. Invalid or oversized identifiers are omitted rather than truncated;
malformed optional records are ignored rather than failing execution. Labels
normalize control characters to spaces and oversized labels are omitted.
`expand_actions(..., presentation = ...)` passes platforms and context to
children that do not declare their own metadata, but never inherits package
ownership into unrelated generated actions.

Bundled producers select only owned facts: Cargo package versions and compiler
triples, Apple output triples, Go OS/architecture and effective cgo settings,
Kotlin JVM levels, Android API levels and native ABIs, Zig's effective optimize
mode, OCI platform sets and immutable digests, Mix environment and dependency
identity, and known test/task/build context. Mix registry dependencies use the
`hex` ecosystem and a package version; Git/local dependencies use `mix`, with a
Git revision or no version respectively. Opaque CMake/Bazel/React Native steps
never claim invisible internal package graphs or worker platforms. Shell/file
operations, runtime test runners, and other actions may correctly omit package
or platform information. Cargo's ambiguous workspace `0.0.0` default is omitted
unless an explicit package version is available. Cargo resolvers annotate
host-tool outputs with the schema-declared `_cargo_host_tool` boolean. This
marker controls presentation and logical-history role, not scheduling or execution placement. The optional, nonconfigurable `_cargo_resolver` string records the resolver's logical label so separate resolver declarations in one package keep distinct histories, including host tools. It does not enter execution or cache identity.

Struo includes this metadata in per-action completion events and preserves it
when replaying cached target outcomes. An event server can show the name and
link each file at the run's Git revision using its own repository integration.
Older servers ignore the additional optional fields; no protocol upgrade or
new required feature is necessary. If optional presentation fields exceed the
server's event-size limit, Struo retains the source links that fit and may omit
an oversized display name or structured context. The action's identity, timing, and result are
preserved.

Consumers must include staged output paths in their declared inputs. Mentioning
a path only in arguments or environment variables does not guarantee that a
cached staging action materializes it. Prefer disjoint staged output trees
rather than a parent directory followed by overlapping child copies. If a native
consumer requires a complete build tree followed by application overlays, each
child copy must declare the staged parent as an input so it is restored first.

Optional toolchain and action identities are encoded separately in the input
hash, including presence and embedded separators. Equal concatenated text in
different fields cannot share a cache key. This identity encoding invalidates
older declared-action cache entries once without changing artifact formats.

The declared action is its executable cache contract. Struo hashes its operation,
arguments, argument files, environment, working directory, path setup,
toolchain identity, declared input contents, and dependency action digests.
Changing target-kind module source without changing that declaration does not
invalidate the action. A rule edit that changes any declared behavior or input
still produces a new digest.

Consecutive actions with `depends_on_prior_actions = False` may run concurrently
when their declared reads, writes, argument files, and cleanup paths do not
conflict. Uncacheable actions and ordering barriers remain sequential. Both
target and action concurrency respect the command's memory budget. Independent
graph targets become ready after their dependencies complete. Command preparation,
portable filesystem operations, output capture, producer repairs, and cached output
restoration use shared invocation admission. Inputs are restored before admitting
their consumer, and each restore attempt releases its admission before repairing a
missing producer. Cancellation does not release a reservation or action lock while
its blocking filesystem work still runs. These execution guards do not change
cache identity or authorize remote graph placement.

## Transitive Sets

Providers often pass a list up the graph that grows with every dependency, such
as headers, include directories, or libraries to link. Copying each
dependency's list into a new one makes the cost of a deep graph grow with the
square of its depth. A transitive set avoids the copy: it holds the target's own
items and references to its dependencies' sets.

```python
headers = transitive_set(
    direct = own_headers,
    transitive = [dep.get("transitive_headers") for dep in ctx["deps"]],
)
```

- `transitive_set(direct = [], transitive = [])` returns a set of strings.
  Entries of `transitive` may be transitive sets, lists of strings, or `None`,
  which is skipped, so a target kind can read dependencies that still provide
  lists.
- The set's items are its direct items, then each entry of `transitive` in
  order, keeping only the first occurrence of each item. That is the list a
  target kind gets by concatenating its own items with each dependency's list
  and removing duplicates, so switching to a set preserves execution inputs
  and arguments. Cache identity also includes set structure; adopting a set
  can invalidate an existing cache entry.
- `set.to_list()` returns the items as a list. It costs the size of the whole
  set; call it only where the items are consumed. Iterating a set, `len`,
  `in`, and `+` fail with a message that points at `to_list()`, so a target
  kind never flattens a set by accident.
- `set.to_list(order = "topological")` places each node before its children,
  including shared children reached through several parents. It uses reverse
  postorder with right-to-left child traversal, preserving left-to-right
  sibling order where dependency constraints allow. Direct items within a
  node keep their order, and duplicate items appear once. The default order
  is `"preorder"`; other order names are rejected. This option only affects
  the returned list, not the set's identity or action-argument traversal.
- `run_action(inputs = ...)` accepts a set or a list of strings and sets.
  Action declarations retain shared set references rather than copying their
  transitive items. Consumers see the same flattened order: list entries keep
  their duplicates, and each set contributes its preorder, deduplicated items
  in place. Persisted declarations use compact digest references for sets and
  resolve them from the workspace before execution; missing references fail
  resolution. Plain string lists keep their existing array representation.
  Input identity composes child digests and binds each input's path, category
  and resolved contents, so changing generated contents invalidates actions
  even when their path sets stay unchanged.
- `cmd_args` retains sets and formatting in the action declaration, including
  response-file contents. Persisted fragments store compact set references;
  replay resolves them from the workspace before materializing arguments.
  Command identity includes the ordered literal arguments, set structure,
  formatting, and `before_each` values without expanding the sets. Changing
  fragment layout can change that identity even when execution arguments are
  unchanged.
- A set is true when it has at least one item, and two sets are equal when
  they hold the same items in the same structure.
- A set returned in a provider reaches dependents as the same set, not a copy.
  Struo stores it under the workspace's `.struo` directory, so a provider kept
  by one invocation still resolves in the next. Before reusing a cached
  provider, Struo validates its referenced nodes and descendants through the
  session's shared registry. Missing or damaged nodes trigger reanalysis,
  which rewrites unverified nodes even when their parent files still exist.

A provider field that may hold either a list or a set, such as one read from
dependencies of several target kinds, can be read as a list with the common
prelude helper `_transitive_list(value)`.

The built-in C target kind provides its transitive headers, include
directories, defines, libraries, archives, and data as sets.

Link options keep their order and repetition within a library, since an
option and its argument, such as `-framework Foo`, belong together. The common
prelude helpers `_linkopt_groups`, `_dep_linkopt_groups`, and
`_linkopts_of_groups` keep each library's options as one group in a
transitive set, so a library reached along several paths contributes its
options once. Flattening uses topological order so a shared dependency follows
all libraries that depend on it, preserving static-library resolution. The C
and Zig target kinds provide these groups as
`transitive_linkopt_groups` beside the flat `transitive_linkopts` list.

## Local execution state

Use `local_execution_state_enabled()` to check the invocation's managed-state
verb. It defaults to `False`, including outside active analysis. Gate
stateful declarations on this verb, preserving the stateless command
when disabled.

`local_execution_state(namespace, key, compatibility, estimated_growth_bytes, *, compatibility_inputs = [], timestamp_inputs = [], outputs = {}, portable = False)`
returns a dictionary with `path`, `compatibility`, `estimated_growth_bytes`
and the nonempty optional fields (including `portable` when `True`).
Use a versioned namespace of 1–128 ASCII letters, digits, dots, hyphens or
underscores. Supply JSON-serializable structural data for `key` and compiler
configuration for `compatibility`. The primitive hashes namespace, key and
the active target build directory into a safe family path under
`.struo/local-execution-state/data/`. It hashes compatibility separately;
changing compiler configuration can reset state without changing its family.
Each encoded identity must fit within 64 KiB. Growth must be a positive
integer byte estimate.

Set `portable = True` only when the tool's private state directory stays valid
if copied to another checkout path on the same machine, and the tool command
does not embed or hash the checkout path into its state compatibility. When an
action with `portable = True` misses in a checkout that has no valid local
state for that family yet, Struo looks up recently committed compatible donor
checkouts on the same machine, acquires non-blocking shared locks on the donor
so concurrent builds never block or collide, and clones the donor's state into
independent files (using copy-on-write reflinks when supported, falling back to
file copies and never hard-linking mutable files). If no idle compatible donor
is available or cloning fails, Struo starts from an empty state directory.
`portable = True` cannot be combined with `timestamp_inputs`, because file
modification times are checkout-specific.

Use optional `compatibility_inputs` for bounded configuration records whose
contents only become available during execution. Each entry must be a
declared action input path; at most 1024 entries and 64 KiB of path text are
allowed. The runtime folds their exact available-input digests into state
compatibility before acquiring state. The Rust prelude names its own and
dependency build-script stdout records here, so changes to emitted compiler
flags or environment reset incompatible state. Leave ordinary sources and
dependency artifact bytes out of this list.

Use `timestamp_inputs` for compilers whose incremental checks depend on source
modification times. Declare these paths as action inputs too, with the same
1024-entry and 64 KiB limits as `compatibility_inputs`. Before execution,
Struo compares their content digests and whole-second modification times with
the previous successful attempt. Changed content requires a later timestamp
tick; preserved, backwards or same-tick timestamps reset private state.
Missing or invalid history also resets it. Failed attempts cannot reuse the
record without recovery.

Use `outputs` to map declared public output paths to regular files relative
to the private state directory. Each source path must stay inside that
directory, without symlinks, empty components, `.` or `..`. The map permits
at most 1024 entries and 64 KiB of combined path text. After successful
execution and input validation, Struo copies these files to their public
destinations before capture. Missing or nonregular private files fail the
attempt, even if an older public output still exists. Public output edits
cannot mutate retained compiler files. Directory mappings are unsupported.

```python
state = None
argv = ["compiler", "source", "-o", output]
if local_execution_state_enabled():
    state = local_execution_state(
        namespace = "example.compiler-state.v1",
        key = [ctx["label"]["id"], "compile"],
        compatibility = {"compiler": compiler_identity, "options": options},
        estimated_growth_bytes = growth_estimate,
    )
    argv.extend(["--state-directory", state["path"]])
run_action(argv, inputs = ["source"], outputs = [output], local_state = state)
```

`run_action(local_state = None)` preserves ordinary action semantics. A
descriptor requires the enabled verb, a safe managed family path, a
compatibility digest and a positive growth estimate. Malformed declarations
fail analysis. One action owns each family. State must not overlap declared
inputs, outputs, redirected streams, response files, input-discovery records,
cleanup or directory-creation paths, including paths of sibling actions.
When enabled, the entire `.struo/local-execution-state` prefix is reserved
against ordinary action filesystem declarations, even in targets without an
owning action. Deferred expansions share invocation-wide family ownership.
Declare state separately in deferred children; they do not inherit a parent's
descriptor.

Keep source and dependency artifact contents out of family and compatibility
keys. Sources remain declared inputs so edits cause recompilation using
retained state. Compatibility should include compiler identity, profile,
features, relevant environment, command shape and dependency identities and
paths. Use stable logical paths, not display labels or cache digests.

The runtime owns state allocation, exclusive ownership, recovery and disk
budgeting. Mutable state is neither an output nor a shared CAS artifact.
Stateful results and their dependent targets stay workspace-local; pure
prerequisites remain shareable. Local-state builds wait for successful
producers before releasing dependents, while independent actions still run
concurrently within the resource pool. It requires local execution
on Linux or macOS. Commands and their descendants must preserve inherited
lease descriptors and stop writing before reporting success; this contract
does not isolate hostile commands. Unsupported executor, sandbox and platform
combinations fail closed. See the
[manifest reference](/reference/manifest#local-execution-state) and
[Rust guide](/guide/graph/rust#local-incremental-compilation) for configuration
and the built-in compiler subset.

Built-in Rust targets admit eligible workspace libraries and binaries using
LLVM or the named `forge` backend. Arbitrary codegen plugin paths remain
stateless. Backend identity, including plugin contents, partitions state
compatibility; selecting a backend never enables managed state by itself.
The named `forge` backend reads `FORGE_CODEGEN_THREADS` for workspace
compilations (positive integer, default one). The compile action reserves
one CPU slot and 512 MiB per worker. External package compilations use one
worker. Above one worker, Struo also sets `-Zthreads` to the worker count for
optimized non-test `rlib` actions unless rustc flags already control threads
or jobs. LLVM compiles build scripts
and procedural macros. They can share compatible native Forge dependencies
on x86-64 and Arm64 hosts running macOS or glibc Linux.

The Rust resolver's `_cargo_local_state_supported` boolean marks LTO profile
variants ineligible even when the profile emits no LTO argument. It defaults
to `True`; target-kind authors should preserve a resolver's `False` value.

## Secrets

`secret(name, sources = [...])` declares a credential by what it is for and
where its value can come from. The value is never part of the declaration:
printing a secret shows only `secret("name")`, and Struo reads the value on
the machine that uses it, when a consumer needs it. Declaring a secret reads
nothing. Consumers take the secret value itself, never its name as a string.
For a walkthrough, see the [Security](/guide/security) guide.

```python
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),
    secret_from_env("STRUO_FORGE_WRITE"),
    secret_from_command(["op", "read", "op://eng/struo-bot/token"]),
])
model_key = secret("model", source = secret_from_env("ANTHROPIC_API_KEY"))
```

- `secret(name, source = ..., sources = [...])` takes exactly one of `source`
  or `sources`. Names are lowercase letters, digits, `-` and `_`.
- `secret_from_env(name)` reads a variable from the environment Struo started
  with.
- `secret_from_command(argv, timeout_seconds = 30, json_path = None,
  version_json_path = None)` runs a command and reads its standard output, up
  to 64 KiB, without the trailing line ending, or the string field at a
  dot-separated `json_path` when it prints JSON. `version_json_path`, which
  needs `json_path` and a different field, names the string or number field
  holding the value's version, which access records carry. A version is at
  most 128 letters, digits, `.`, `_`, `:`, or `-`, and never contains the
  value; anything else fails the read. The
  program is an absolute path or a bare name. A bare name is looked up on
  `PATH` with the workspace's directories left out, so a program committed to
  the repository never runs. The program runs from the filesystem root with
  that same `PATH`, and without variables that name a workspace directory, so
  a helper or interpreter it starts can't come from the repository either. The
  command must exit with status 0 within the timeout, at most 300 seconds.
- `secret_from_file(path, json_path = None, version_json_path = None)` reads an
  absolute path outside the workspace, or the string field at a dot-separated
  `json_path` of a JSON file, with the value's version at `version_json_path`.
- `secret_from_user_config()` uses the source this machine's user configuration
  names for the secret.
- `secret_from_provider(provider, reference)` reads `reference` from the
  secrets manager the root manifest declares as
  `[secret_providers.<provider>]`, such as `onepassword` or `vault`. The
  provider's module turns the reference into one of the sources above,
  usually a command, so those rules apply to it; see
  [Secret providers](/reference/manifest/#secret-providers) for the kinds and
  their references.

Struo uses the first available source in order. An environment source is
available when its variable is set, even to an empty value; a file source when
the file exists; a command source when its program is found; a provider
source when the source its provider returns is available; and a user
configuration source when the user configuration has an entry for the secret.
An available source that fails, or returns fewer than 8 bytes, fails the
secret. Struo never falls back to the next source after a failure, so a broken
secret manager session is never silently replaced by another credential.

The user configuration, `~/.config/struo/config.toml`, sets a machine's own
source under the secret's name:

```toml
[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-s", "struo-bot", "-w"] }
```

`source` sets exactly one of `env`, `command` (with an optional
`timeout_seconds`), or `file` (with an optional `json_path`). An entry is used
only for a secret whose declaration lists `secret_from_user_config()`, and a
consumer refuses an entry for a secret that doesn't, so the user configuration
never overrides a definition that didn't ask for it.

### Secrets in actions

`run_action(secrets = {"VAR": secret_value})` hands a declared secret to a
command as the environment variable `VAR`:

```python
registry = secret("registry", sources = [
    secret_from_provider("team", "ci/registry-token"),
    secret_from_env("CI_REGISTRY_TOKEN"),
])

run_action(
    argv = ["publish", "--registry", "https://registry.example.com"],
    secrets = {"REGISTRY_TOKEN": registry},
    outputs = [receipt],
    cacheable = False,
)
```

Analysis records the secret's name and sources, never its value, so the
action's identity and everything that prints or records it hold only the
name. Struo reads the value when the command starts, and only if it starts.
The rules:

- `secret_caching` sets how the secrets affect reusing the action's result:
  - `"never"`, the default, requires `cacheable = False`. The action always
    runs, and the outputs it keeps stay in this machine's local cache, so
    nothing it fetched with the credential reaches a shared cache.
  - `"local"` leaves the secrets out of the cache key and keeps results in
    this machine's local cache only, so a result is never shared with anyone
    who lacks the credential.
  - `"identity"` reads each secret before the cache lookup and puts its
    fingerprint in the cache key in place of the value. Results reach the
    shared cache only when the root manifest sets
    [`[secret_fingerprints]`](/reference/manifest#secret-fingerprints) and its
    variable is set; with a machine key they stay in the local cache. A
    later build never skips the action because nothing changed on disk, so
    a rotated credential always gets its own lookup.
  
  `"local"` and `"identity"` refuse `cacheable = False`, and `secret_caching`
  without `secrets` is an error.
- It runs on this machine. An action with secrets refuses a remote execution
  binding, private artifact outputs, and `inherit_parent_env`, so the value
  never leaves the machine that read it. It also refuses `stdout` and
  `stderr`, since Struo hides secret values in the output it shows and keeps,
  not in streams sent to a file.
- A secret is always a whole environment variable. `argv`, `env`, and
  argument files can't name a secret, and a variable can't be in both `env`
  and `secrets`.
- Each secret is read at most once per run. Every action that names a secret
  must declare it with the same sources; one name never stands for two
  credentials.
- Struo replaces the value, raw or encoded, with `***` in the command's
  output before it stores, shows, or reports it, and in failure messages.
  Files the command writes are its own, including a stream sent to a file
  with `stdout` or `stderr`; don't write the value into an output.
- A secret can't use a dynamic loader variable name, such as one starting
  with `LD_` or `DYLD_`.
- Every hand-over is recorded with the secret's name, the action that
  received it (target, verb, and action index), the kind of source, and the
  provider. Run event servers that support it receive the same record; see
  [Access Records](/guide/security/access-records).

## Loops

Every `struo.star`, and every file it loads, can call these helpers to write a
[`loop`](/reference/prelude/loop) target. Inside the function that
`loop(run = ...)` names, a step runs and returns its result. In a `steps` list,
it returns a plain value the loop's attributes hold, so a typo in a helper's
arguments fails when the file loads, and a wrong step reference fails when the
loop is analyzed. A file may define its own function with one of these names; its
definition wins in that file.

### Results

What a step returns inside a loop function has three fields:

- `.ok`: a verb step passed, a review has no findings of severity `error` or
  `warning`, a person said yes or approved, or an `edit` changed the code to
  something the run did not have yet.
- `.output`: the data of an `ask_agent`, the findings of a `review`, or the
  targets and failures of a verb step.
- `.note`: what a person wrote with an answer to `ask_person`.

`build`, `test`, `lint`, `verb`, and `review` start at once, and the function
goes on; reading a field waits for them, so checks in a row run together. Every
other step waits for the checks before it. A step that cannot run, for example
because a credential is missing, stops the run for a person to look at and never
reaches the function.

`feedback` takes a result or a list of results and hands the step the reasons of
those that are not ok. `sees` takes a list of results and hands the step what they
returned. `advisory = True` lets the function act without reading a check's
result.

### Steps

- `edit(name, agent = None, command = None, candidates = 1, when = None, sees = [], feedback = None)`:
  an agent, or a fixed command such as `["cargo", "update"]`, changes the code,
  and Struo commits the result. Set exactly one of `agent` and `command`.
  `candidates` starts that many attempts in parallel.
- `review(name, agent, target = None, reuse = "run", when = None, sees = [], advisory = False)`:
  an agent returns findings about the latest commit, for `target` or the whole
  workspace. `reuse = "across_runs"` lets a later run reuse the result.
- `ask_agent(name, agent, output, reuse = "run", when = None, sees = [], feedback = None)`:
  an agent returns data matching the package-relative JSON Schema `output`. It
  cannot change code.
- `ask_person(name, question, output = None, when = None, sees = [])`: asks a
  person and waits for the answer. In a function the answer is yes or no with an
  optional note, and each call is a new question. In a `steps` list the answer is
  any JSON, structured when `output` names a schema.
- `build(targets = [], affected = False, rerun = False, name = "build", when = None, advisory = False)`,
  `test(...)`, and `lint(...)` take the same arguments, with `name` defaulting
  to `test` and `lint`. They apply the verb to the targets at the latest
  commit. `affected = True` selects the targets the change can reach, and
  `rerun = True` ignores earlier results. A target is a workspace path such as
  `"services/payments"`; in a `steps` list, `input("name")` takes it from the
  loop's inputs.
- `verb(verb, targets = [], name = None, affected = False, rerun = False, when = None, advisory = False)`
  applies any other verb; `name` defaults to the verb.
- `action(name, effect, without_approval = False, when = None, sees = [])`:
  changes something outside the repository. Forge modules such as
  `open_pull_request` build actions.

These work only inside a loop function:

- `changed(*globs)`: whether the change since the run's base touches matching
  paths.
- `permission(name, by, agents)`: waits until a person with the role `by` lets
  the run use `agents`. Each call asks once. On a server, only a person on the
  server can grant; on this machine, `struo loop grant` does at an interactive
  terminal.
- `wait_for(name, observe, approval = False)`: waits until the command `observe`
  reports that a state holds, which is ok, or fails, which is not. It prints
  `{"state": "holds"}`, `"fails"`, or `"pending"`, with the commit it describes as
  `"revision"`; the other fields it prints reach the step that gets the result as
  `feedback`. `approval = True` counts it as an approval, which an action that
  merges needs.

A name that ends in `:` and a number is refused, because Struo names a step's
later calls that way, such as `confirm:2`.

### Conditions in a `steps` list

- `require(*conditions, else_back_to = None, name = None)`: the run continues
  when every condition holds. When one fails, the run goes back to the earlier
  `edit` or `ask_agent` that `else_back_to` names, or fails without it. An
  unnamed `require` is named `require`, then `require_2`, and so on.

`when` takes a condition, a list of conditions that must all hold, or
`any_of(...)`; the step runs only when it holds. `sees` names earlier steps
whose outputs reach the step as data. Inside a function, these helpers fail and
name what to write instead.


- `passed(step)` and `failed(step)`: a verb step succeeded, or failed, at the
  latest commit.
- `clear(step, blocking = ["error", "warning"])`: a `review`, `ask_agent`, or
  `ask_person` step has no findings at those severities.
- `touches(*globs)`: the change since the run's base touches matching paths.
- `answered(step)`: a person answered the `ask_person` step.
- `any_of(*conditions)`: at least one condition holds.
- `observed(name, observe, approval = False)`: a command reports the state, as
  forge modules do. `observe` prints `{"state": "holds"}`, `"fails"`, or
  `"pending"`, with the commit it describes as `"revision"`. `approval = True`
  counts it as an approval, which an action that merges needs.
- `granted(name, by, for_run = False)`: a person with the role `by` allowed
  what the steps after this `require` can do, up to the next `require`. Use it
  only directly in a `require`; each grant needs its own `name`. A grant covers
  the commit those steps start from and the commits they make, so a send-back
  into them asks again, unless `for_run = True` keeps one grant for the whole
  run. On a server, only a person on the server can grant; on this machine,
  `struo loop grant` does at an interactive terminal.

### Effects and commands

- `effect(observe, apply, merges = False, push = False, protected_paths = [])`:
  `observe` prints `{"done": true}` when the destination is already in the
  intended state, and `apply` brings it there. `push = True` pushes the run's
  branch before `observe`. An effect with `merges = True` always needs an
  observed approval. `protected_paths` lists globs the destination treats as
  configuration, such as CI workflows; a loop holding the effect fails any
  agent's commit that touches them.
- `command(argv, secrets = {}, timeout_seconds = 120, literals = {})`: a command that runs on
  the machine running the loop, outside any sandbox. `secrets` maps an
  environment variable to a `secret(...)`. Arguments may use `{revision}`,
  `{branch}`, `{base}`, `{run_id}`, `{call_id}` (an id that stays the same when a
  run repeats a call), `{summary}` (a Markdown file), `{input:<dot path>}`,
  `{output:<step>}` (a JSON file), and `{literal:<name>}`, the text `literals`
  holds under that name. Pass text an agent or a person wrote through `literals`,
  so nothing inside it is replaced.

### Agents

- `agent(harness, program, args, prompt, env = {}, model = None, pins_model = True, upstreams = [], allow = [], read_only = [], home_files = [], timeout_seconds = 3600, memory_mb = 2048)`
  describes an agent CLI for a harness module. `args` and `env` may use
  `{prompt}` (the prompt text), `{request}` (a JSON file with the task data),
  `{output}` (the file the agent writes its JSON result to), `{output_schema}`,
  `{model}`, and `{upstream:<name>}` (the proxy URL for an upstream).
  `read_only` lists host paths the agent sees, and may use `{which:<program>}`
  for the program's path on `PATH` and `{which_root:<program>}` for its install
  prefix, two directories up. `home_files` lists files under the user's home
  that the sandbox's private home gets a copy of.
- `upstream(name, url, header, value, secret, methods, path_prefixes)`: a
  service the step proxy forwards to, adding `header` with `value`, in which
  `{secret}` stands for the secret's value. The agent never sees the value.
- `amp(prompt, model = None, timeout_seconds = 3600)` runs the Amp CLI in
  execute mode against `https://ampcode.com` through the proxy. Its `amp`
  secret comes from the user configuration, then `AMP_API_KEY`. Amp picks its
  own model, so `model` is only recorded.
- `claude(prompt, model = None, timeout_seconds = 3600)` runs Claude Code in
  print mode against `https://api.anthropic.com` through the proxy, passing
  `--model` when `model` is set. Its `anthropic` secret comes from the user
  configuration, then `ANTHROPIC_API_KEY`.

`prompt` is a package-relative Markdown file.

### GitHub

These helpers run the `gh` CLI with the `forge-write` secret as `GH_TOKEN`,
taken from the user configuration, then `GH_TOKEN`, then `gh auth token`.

- `open_pull_request(title, name = "open_pull_request", when = None, sees = [])`
  pushes the run's branch and opens a pull request into the base branch with
  the run's summary as its body, unless one is already open. In a `steps`
  list, `title` may use the command placeholders, such as
  `"Fix #{input:issue.number}"`.
- `comment_on_issue(body, issue = None, name = "comment_on_issue", when = None)`
  comments on an issue, by default the one whose number is the input
  `issue.number`. Continuing a run never posts the same comment twice.
- `wait_for_approval(name = "approval")`, inside a function, waits until a
  person approves the pull request's current head commit, which is ok, or
  requests changes on it, which is not. As `feedback` it hands over the text of
  those reviews, but not comments on single lines.
- `merge(name = "merge", when = None)` squash-merges the pull request only when
  its head is still the verified commit.
- `approved()`, in a `steps` list, holds when the pull request's review decision is approved and
  a reviewer approved its current head commit, fails when a reviewer's latest
  review requests changes on that commit, and is pending otherwise, including
  when the only approval is of an earlier commit. It counts as an approval.
- `no_requested_changes()`, in a `steps` list, fails when a reviewer's latest review requests
  changes on the current head commit and holds otherwise.
- Opening and merging a pull request protect `.github/**`, so a commit made for an agent can never
  change the workflows that run when the branch is pushed.

### Secrets

`secret`, `secret_from_env`, `secret_from_command`, `secret_from_file`,
`secret_from_user_config`, and `secret_from_provider` take the same arguments
as in [Secrets](#secrets), and declare the secrets that `command(secrets = ...)`
and `upstream(secret = ...)` use.

## Deferred Action Planning

`expand_actions(implementation, inputs, outputs, args)` declares a planning
barrier. After preceding actions finish, Struo restores its `inputs` and calls
the named exported Starlark function from the same module environment. This
lets a compiler's dependency scan describe further cacheable actions without
running the compiler during initial analysis.

Declare every file the callback reads in `inputs`, including dependency
artifacts it hashes or inspects. A cached dependency can leave those files in
the cache rather than on disk; the planning barrier restores only declared
inputs before calling the callback.

Use `read_artifacts = {path: byte_limit}` for generated UTF-8 text that must
come from a successful command rather than from a workspace file reopened
during planning. Each path must be a canonical declared input and an exact
output of a preceding command in the same target. This currently requires
an uncached local command with sandbox off and unrestricted network, without
intermediate outputs, stream redirects, argument files, or an inherited parent
environment. All its declared outputs, including co-outputs not read by the
planner, must be regular files. Commands that produce directory or symlink
outputs should use a separate action for the planner artifact. Struo runs the
selected producer's command and filesystem setup in a fresh execution directory
with copied inputs. This stages inputs and outputs but does not provide
OS-enforced filesystem isolation. The producer and its descendants must finish
writing before the command exits. Struo bounds and checks the captured file
before storing it, then verifies the local blob against the capture digest before
passing `ctx["artifacts"][path] = {"digest": hex_digest, "text": text}` to
the callback. Each barrier accepts up to 64 files and 8 MiB in total. When
barriers share a producer, Struo budgets capture across their combined files
using the largest requested limit for each file. Each barrier still enforces
its own limits. These limits do not constrain how much the command writes to disk.

The callback receives `ctx.args`, `ctx.inputs`, `ctx.outputs`, `ctx.build_dir`,
and `ctx.label` (`id` and `package`). It declares ordinary actions and returns
`None` on success, or one structured diagnostic with `code`, `message`,
`target`, `attribute`, and `repairs`. Every promised output must be produced
by a declared action. Recursive expansion is rejected. The callback runs under
the resource budget, and its child actions use normal caching and scheduling.

```python
def finish_plan(ctx):
    scan = json_decode(host_file_read(workspace_root() + "/" + ctx["inputs"][0]))
    run_action(
        argv = [ctx["args"]["compiler"]] + scan["arguments"],
        inputs = scan["inputs"],
        outputs = ctx["outputs"],
    )
```

Initial action queries show the scan and planning barrier, not the expanded
commands. Isolated contract validation reports this limitation rather than
running prerequisite builds. Execution evidence contains the expanded actions.
Targets with deferred actions currently replay planning on warm builds instead
of using the whole-target shortcut; their individual actions still reuse cache
entries.

`content_sha256(text)` hashes text without filesystem access.
`host_tree_sha256(path)` hashes an absolute host directory's contents and
structure, using metadata-validated cached digests on later invocations.
It records the tree as an analysis observation and rejects symbolic links
that escape the tree. Entry paths and symlink targets must be valid UTF-8;
invalid text is rejected rather than assigned an ambiguous digest. Literal
backslashes in Unix names remain literal characters, while Windows directory
separators use the portable forward-slash spelling.
Together with `host_file_sha256(path)`, these primitives
let target kinds include host tools and development kits in action identity.
They identify host inputs; they do not make those inputs remotely available.

## Apple Worker Toolchains

Apple target kinds consume `execution_context().properties.apple` when remote
execution is selected. The versioned description binds compiler and SDK paths
to the selected immutable environment. It must declare `schema_version = 1`,
matching `environment`, `os = "linux"`, `arch` (`arm64` or `x86_64`), absolute
worker `bin`, `developer_dir`, `tools`, and an `sdks` dictionary keyed by SDK
name, such as `iphonesimulator`. Each SDK declares `sdk_path` and `resource_dir`;
optional `plugins` and `plugin_server` must be supplied together. Optional
`programs` paths select tools such as `rcodesign`, `libtool`, or `lipo`.
Optional `env` contains explicit worker environment variables. Optional SDK
`profile_runtimes` maps platform suffixes to installed profiling archives.

The image and complete description contribute to toolchain and analysis
identity. Worker paths are not inspected or executed on the coordinator, and
coordinator environment variables are not inherited. The native Xcode resolver
still reads the original project and resolves package sources on macOS;
declared inputs and dependency outputs transfer through normal action staging.
Missing or mismatched descriptions fail rather than selecting coordinator
compilers. Local analysis retains existing host tool discovery.

This cross-host path supports ordinary C/Swift compilation and ad-hoc signing,
not arbitrary Xcode builds. Explicit modules, Swift macro compilation, SwiftPM
build-tool plugins, Catalyst, and Apple test/run runtimes are rejected.

## Native Swift Optimization

Native Xcode targets use `-O` when `SWIFT_OPTIMIZATION_LEVEL` is absent,
including in a configuration named Debug. An explicitly empty value emits no
optimization flag; explicit values such as `-Onone` retain their native meaning.
These compilation defaults precede `OTHER_SWIFT_FLAGS`, so an authored
optimization flag takes precedence as it does in Xcode.

## Native Clang Optimization And Debug Information

Native Xcode targets compile C-family sources with `-Os` when
`GCC_OPTIMIZATION_LEVEL` is absent. An explicitly empty setting emits bare
`-O`; explicit levels such as `0`, `2`, and `s` emit `-O0`, `-O2`, and `-Os`.
Native debug settings default to DWARF. Disabled
`GCC_GENERATE_DEBUGGING_SYMBOLS` or an empty `DEBUG_INFORMATION_FORMAT` disables
Clang debug generation. Authored compiler flags follow these defaults, so an
explicit `-g0` or optimization flag takes precedence.

The resolver sets the non-configurable `list<string>`
`_xcode_clang_link_flags` on `apple_application` and `apple_executable`.
These native optimization flags apply only when Clang links the product,
never to a Swift linker or a dependent target. An explicitly empty optimization
setting emits no link optimization flag. `OTHER_CFLAGS` and
`OTHER_CPLUSPLUSFLAGS` remain compile-only.

## Native Application Swift Debug Information

The native Xcode resolver sets the non-configurable string
`_xcode_swift_debug_default` on `apple_application` to `dwarf` or `none`,
according to `GCC_GENERATE_DEBUGGING_SYMBOLS` and
`SWIFT_DEBUG_INFORMATION_FORMAT`, falling back to `DEBUG_INFORMATION_FORMAT`.
On macOS, the Apple kind adds
frontend DWARF generation after authored Swift flags when the setting requests
it, matching Xcode's effective precedence even after `-gnone` or a response
file. The application declares the Swift object directory when it must
retain objects for the executable's debug map. Linux execution does not apply
this native Xcode debug default.

## Native Asset Symbol Extensions

`apple_application.asset_symbol_extensions` is an optional Boolean controlling
framework extensions in generated Swift asset symbols. Omission preserves the
asset compiler's default for handwritten targets. The native Xcode resolver
selects this attribute from
`ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS`: `YES`, `1`, and
`TRUE` enable extensions, case-insensitively; absent, empty, and `NO` settings
disable them, matching native Xcode.
This selection affects Swift symbol generation, not asset catalog compilation.

## Swift Framework Debug Information

`apple_framework` honors `emit_dsym` for Swift-only framework compilation,
including native Xcode frameworks. For authored targets, when no debug level is present,
it emits frontend DWARF without implicitly running `dsymutil`. Explicit Swift
debug flags retain precedence on authored targets. The framework declares and retains the object
directory needed by its debug map in both batch and whole-module compilation.

The native Xcode resolver also selects `emit_dsym` for libraries and frameworks
from the same generation and format settings as applications, and appends
frontend DWARF generation after authored flags when enabled. The default
retains DWARF even after `-gnone`; `GCC_GENERATE_DEBUGGING_SYMBOLS = NO` or an empty
`DEBUG_INFORMATION_FORMAT` disables it unless an authored Swift debug flag
requests it.

## Apple Compiler Warning Flags

The native Xcode resolver sets `_xcode_clang_warning_flags` on
`apple_library`, `apple_framework`, `apple_executable`, `apple_application`,
and `apple_test_bundle`. This non-configurable `map<string,string>` defaults
to `{}` and maps Clang language names to JSON-encoded flag lists. The Apple
kinds apply these flags before `clang_flags` and per-source flags, so authored
flags can override the warning policy. The resolver derives Swift warning flags
from `SWIFT_SUPPRESS_WARNINGS` and `SWIFT_TREAT_WARNINGS_AS_ERRORS` and includes
them in `swift_flags`.

## Apple Header Inputs

The native Xcode resolver sets `_xcode_header_input_dirs` on `apple_library`,
`apple_framework`, `apple_executable`, `apple_application`, and
`apple_test_bundle`. This non-configurable `list<string>` contains
package-relative directories to scan for header inputs without adding compiler
search paths. The resolver uses it for Swift source directories whose headers
may participate in relative includes, and for sources or headers at the
workspace root. Authors configure compiler search paths
through `private_header_dirs`; Swift source membership alone does not add a
Clang search path.

## Apple Runtime Search Paths

`apple_application` and `apple_executable` accept the non-configurable boolean
`_omit_default_runpath`, which defaults to `false`. The native Xcode resolver
sets it to `true` and emits the resolved `LD_RUNPATH_SEARCH_PATHS` in linker
order instead of adding an implicit framework runpath. An unset native setting
therefore adds no framework runpath. Authored targets retain their default
framework runpath unless they set this marker; an identical explicit linker
runpath is not added twice.

## Native Application Embedded Frameworks

The native Xcode resolver sets `_xcode_unlinked_frameworks` on
`apple_application` when the application copies a framework product of another
target without listing it in its link phase. This non-configurable
`list<string>` is unset by default and contains package-relative target
references. The application still builds, embeds, and searches those
frameworks, but does not name them on its link line, so the executable loads
them directly only when its own sources import them, as with Xcode. A framework
that another linked dependency passes through stays linked.

## Native Unit Test Framework Copies

The native Xcode resolver sets `_xcode_test_framework_embeds` on
`apple_test_bundle` for iOS Simulator unit tests that do not designate a host.
This non-configurable `list<string>` is unset by default and contains
package-relative target references for frameworks explicitly copied into the
test bundle's `Frameworks` directory. The resolver sets an empty list when no
such copies are authored. Hosted tests and tests without this attribute keep
the usual runtime framework copying.

For an unhosted test where a source-built framework and an XCFramework slice
share a bundle name, authored copies take precedence over inferred copies. Two
authored copies to the same destination still fail. If neither copy is
authored, the test runner searches the separate framework locations without
embedding either.

## Apple Generated Files

`swift_package_build_tools` exposes the `apple_generated_files` provider to
`apple_library`, `apple_application`, `apple_test_bundle`, and `swift_macro`.
The provider contains `label_id`, `generated_files_root`,
`generated_target_name`, `generated_build_role`, `generated_clang_flags`, and
either `build_tool_replies` or `build_tool_manifest`. A target Struo plans
lists in `build_tool_replies` one JSON file per plugin, holding the messages
that plugin sent; a target the Swift toolchain plans names SwiftPM's planning
manifest in `build_tool_manifest`. The root, replies, and manifest are
workspace-relative paths; the role is `tools` or `destination`. Consumers read
the replies or the manifest after the dependency finishes. They include
declared command outputs and
discovered prebuild outputs, not arbitrary plugin scratch files. Sources enter
compilation, headers enter the compiler's search paths and declared inputs, and
resources enter the consumer's resource bundle. Directory resources retain their
basename and contents, even when they contain source-like files.

Macros stage dependency resource bundles beside their host executable.
`transitive_plugin_resource_inputs` carries these paths through library and
framework providers. Swift compilation and dependency scans include them as
inputs because a macro can read its resources while expanding client code.
`transitive_plugin_resource_bundles` supplies dependency bundle descriptors only
to macro implementation tests, without embedding host resources in applications.
`transitive_plugin_framework_search_dirs` and `transitive_plugin_framework_files`
make the macro's dependency frameworks available when compiling those tests.

A `swift_package_build_tools` target with `plugin_plan` set depends on the
`swift_package_plugin` targets that compile its plugins, described under
[Swift Package Plugin](#swift-package-plugin). It writes each plugin a request
describing the package graph around `target_name`, runs the plugin, and
declares the prebuild and build commands from its replies as deferred actions. The plan is JSON with the consuming
`package`, the `plugins` to run in order (each a `name` and the `label` of its
compiled plugin), any `missing` plugin names, `run_output_free`, and the
`packages` the plugin is told about. Each package has its `identity`, `name`,
workspace-relative `path`, `origin`, `tools_version`, `dependencies`,
`products`, and `targets`; targets of the consuming package carry their `files`
as path and role pairs. The `identity` of a package at the workspace root is
empty: Swift Package Manager names that package after its directory, so the
plan leaves the name out and the request tells the plugin the checkout
directory's name. The plan therefore does not change with the checkout
location.

The synthetic target takes `package_path`, `target_name`, optional
`plugin_plan`,
`dependencies`, `per_language_clang_flags`, `traits`, `declares_traits`, `build_role`, `platform`,
`minimum_os`, `sdk_variant`, `configuration`, and `xcode_developer_dir`.
The remaining paragraph describes a target without `plugin_plan`, which the
selected Swift toolchain plans.
Dependency records are JSON strings keyed by package identity, with an absolute
checkout `path`, the authoritative `pin` record, and exact manifest `locations`.
Only the consuming package becomes a planning root. Local source-control mirrors
and strict lockfile resolution preserve pins without applying root traits to
dependencies. Explicitly empty trait selections disable defaults only for
packages that declare traits. Destination metadata selects the planning SDK and
triple. Names containing `debug` or `development`, case-insensitively, select debug
planning; other configuration names select release.
Host consumers have separate host-platform plans. If SwiftPM emits only its
destination role for a package with no internal macro, consumers use that role
within the isolated host plan. Generated C and C++ sources retain their language's
warning policy, and generated C++ sources add the C++ runtime link dependency.
SwiftPM compiles host tools and evaluates
plugins during a budgeted local action, without building ordinary application
products. Deferred actions preserve each build command's argument vector,
environment, working directory, inputs, and outputs. Planning and command
execution inherit the environment and bypass caching. Native consumers retain
their usual content-addressed actions. The implementation follows
[swift-build's custom task model](https://github.com/swiftlang/swift-build/blob/main/Sources/SWBTaskConstruction/TaskProducers/OtherTaskProducers/CustomTaskProducer.swift).

## Swift Package Plugin

`swift_package_plugin` compiles one Swift package build-tool plugin and a small
host program that exchanges messages with it, and exposes the
`swift_package_plugin` provider to `swift_package_build_tools`. The provider
contains `label_id`, `plugin_name`, `plugin_executable`, `plugin_host`,
`plugin_tools` (each tool's `path` and supported `triples`, by the name the
plugin asks for), and `plugin_search_directories`. Paths are
workspace-relative. The target takes `package_path`, `plugin_name`,
`tools_version`, `tools`, and `xcode_developer_dir`; its `srcs` are the
plugin's Swift sources. `tools` is a JSON list whose entries carry a `name`
with the `deps` that may build it, or the `bundle` path of an executable
artifact bundle.

## Executable And Container Providers

Native binary target kinds can publish the shared `struo_executable` provider.
It carries the executable path, runtime files, operating system, architecture,
architecture variant, and linkage. Consumers depend on that provider instead
of branching on the language that produced the program.

The built-in `oci_layer` and `oci_image` target kinds use
[`oci` as the abbreviation for Open Container Initiative](https://opencontainers.org/).
An `oci_layer` packages native executable providers and source files into a
deterministic filesystem layer, optionally gzip-compressed with `compress` and
extended with `symlinks`. It can also pass through an existing uncompressed
layer archive during incremental adoption. An `oci_image`
assembles ordered layers, runtime configuration, a content-addressed image
layout, and an archive accepted by
[Docker](https://www.docker.com/). Neither needs Docker or any interpreter:
the layout is written by ordinary declared actions after the layers exist.
Both native images and Dockerfile-backed images publish the shared
`container_image` provider.

An `oci_image` can extend a `base` dependency, any `container_image` provider
that exports a layout. The new layers, runtime configuration, and history are
appended to the base image's. `entrypoint` resets an inherited `cmd` unless
`cmd` is also set, and `env`, `labels`, `exposed_ports`, and `volumes` merge
with the base. `tag` and `tags` name the image, one layout entry per name.
An `oci_index` combines single-platform images into one multi-platform
index, rejecting two images for the same platform. An `oci_pull` fetches one
image by content digest into a layout, keeping `platform` (or `all`), so the
result is immutable and cacheable. An `oci_import` extracts an existing image layout archive (`.tar`, `.tar.gz`, `.tgz`) with `tar` and exposes it as an image. An `oci_load` target loads an image archive
into a local engine when run, and an `oci_push` target publishes an image or
index when run, keeping its manifest digest. Setting `sign` on an
`oci_push` signs the pushed digest with cosign. Pull and push use
[crane](https://github.com/google/go-containerregistry/blob/main/cmd/crane/doc/crane.md)
and the Docker configuration for credentials; load uses `docker` or `podman`.

```toml
[[target]]
name = "server_layer"
kind = "oci_layer"

[target.dependencies]
programs = ["server"]

[[target]]
name = "server_image"
kind = "oci_image"

[target.dependencies]
layers = ["server_layer"]

[target.attrs]
tag = "server:latest"
cmd = ["serve"]
env = { LOG_LEVEL = "info" }
working_dir = "/app"
```

When a layer contains exactly one executable, the image uses that executable
as its default entry point. Explicit `entrypoint`, `cmd`, `env`, `user`,
`working_dir`, `stop_signal`, labels, annotations, and exposed ports override
or extend the runtime configuration. Layer metadata defaults to zero for the
numeric owner, group, and modification time so identical inputs produce
identical bytes.

The `dockerfile_image` target kind defaults to `execution_mode = "auto"`, which
translates instructions into separate actions and runs one whole-file BuildKit
action when the Dockerfile uses syntax that cannot be translated or an option
that needs whole-file execution. The provider records the resolved
`execution_mode` and any `fallback_reason`, and the `lint` verb reports a
`whole_file_execution` note naming the reason.
Struo owns Dockerfile instruction, dependency and context-input loading without
running Docker or Buildx. Literal Compose and Bake paths can supply context
hints, not service or task graphs. Unresolved, inherited, matrix or inline
context declarations report `dockerfile_context_unsupported`; declare explicit
Dockerfile and context paths to avoid hint inference. Metadata queries do not
acquire base-image configuration. During instruction build analysis, unavailable
or unsupported ONBUILD configuration reports `dockerfile_base_config_unknown`
rather than assuming no triggers. OCI providers preserve unknown trigger state
as `None`. Explicit whole-image BuildKit execution remains available; delegating
image execution does not delegate graph loading.
Native project discovery creates an `image` target for each `Dockerfile`. The
Dockerfile's directory supplies its build context unless a local Compose or
Bake definition names a different one. Named Dockerfiles ending in `.template`
or `.tmpl` are not discovered automatically. Struo uses the selected
Buildx builder when it supports image-layout exports. When Docker's built-in
builder is the implicit default, Struo provisions and reuses a dedicated
container builder for the current Docker endpoint without changing the
selection. Set `BUILDX_BUILDER` to select a remote builder, or declare a target
to configure a different Dockerfile, context, and caching policy.
Starlark translates instruction boundaries and stage references into separate
actions. Each action consumes declared context files and prior image snapshots,
then produces an [Open Container Initiative image layout](https://github.com/opencontainers/image-spec/blob/main/image-layout.md).
[BuildKit](https://docs.docker.com/build/buildkit/) executes the individual
instruction. `RUN` commands keep their image filesystem, environment, user,
working directory, and shell. Stage-scoped arguments and environment values are
resolved during analysis, following Docker's scope and inheritance rules, and
written into each instruction's definition; an `ARG` default that depends on
the base image's own environment is not translatable. Cross-stage `COPY` and bind mounts declare their source
snapshots as action inputs. Only stages reachable from the selected stage
execute, and archive export is a separate action.
In auto mode, a trailing group of `LABEL` instructions after a filesystem
step can run in the export action. Editing those labels still reuses the
preceding filesystem snapshot when its inputs are unchanged.
Intermediate layouts preserve filesystem timestamps between instructions;
`source_date_epoch` fixes the image creation time. BuildKit does not rewrite
layers imported from a snapshot, so file timestamps inside the archive reflect
when each instruction ran unless `reproducible_layers = true`, which rewrites
each instruction's layer to `source_date_epoch` as it is exported. Whole-file
mode normalizes the final layers.

Instruction mode requires a running Docker engine with Buildx and nothing
else. Struo provisions
a container builder when the selected builder cannot export image layouts.
That builder cannot see base images stored only in the local Docker image
store. Use whole-file `buildkit` mode with Docker's built-in builder and
`pull = false` for those images, or publish the base image to a registry and
pin its digest.

The `images` dependency role passes `container_image` targets to the Dockerfile
as named build contexts, so `FROM name` and `COPY --from=name` resolve to a
content-addressed layout instead of a registry. The `programs` role passes
native executables the same way, as a directory holding the executable under
its file name. A context is named after its target; `context_names` maps a
target to another name, including a registry reference such as `alpine:3.23`,
which then replaces that reference wherever the Dockerfile uses it and counts as
pinned for `cacheable`. `tag` and `tags` name the archive entries. Builds with a
container or remote builder also export a `layout` that other targets can use.

Instruction execution exposes `layout` and `plan` output groups in addition to
`archive` and `metadata`. The plan records source lines, instruction identities, snapshots,
and advisory diagnostics. Metadata queries expose the parsed instructions and
diagnostics without contacting Docker. Literal copy sources are tracked
individually, together with the destinations of any symbolic links they reach.
Wildcards, variable sources, and context bind mounts retain the full context
input set conservatively. Empty directories in the context are inputs, so a
copied tree keeps them. Generated definitions always exclude
Struo runtime state from the context.

The `lint` verb uses the shared lint provider and emits warnings with
`code`, `target`, `attribute`, source line, and suggested `repairs`. Checks cover
mutable base references and syntax frontends, copy sources missing from the context, package repositories, downloaded pipelines, and
authentication mounts. Findings are advisory, can have false positives, and
never change the explicit `cacheable` decision. Clean results do not prove
reproducibility.

Set `execution_mode = "buildkit"` to delegate the complete recipe to BuildKit
as one action. This mode supports heredocs, `ONBUILD`, `# syntax=` frontends,
a backtick escape directive, multiple declarations in one `ARG`, and extended
argument expressions. It also owns the `export_cache`, `cache_to`, and `caches`
dependency contracts described below. With `execution_mode = "instructions"`,
unsupported syntax fails with the source line and this setting; `auto` switches
to it instead, and lint and metadata queries never fail on such syntax.
Docker and its selected Docker Buildx builder must be reachable when Struo
analyzes a build so the toolchain identity can include the builder driver and
BuildKit version. Metadata and affected-file queries infer context inputs
without contacting Docker.

Instruction snapshots require known base-image `ONBUILD` semantics. For direct
bases, use a single-image manifest `name@sha256:<digest>` and an explicit literal
platform, either in `FROM --platform=...` or the target's `platform`. Struo uses
`crane manifest` to reject multi-platform indexes and `crane config --platform`
to verify the configuration's operating system, architecture and requested
variant. Mutable tags, implicit or dynamic platforms, unavailable configuration
and mismatches fail with `dockerfile_base_config_unknown` before snapshots,
including in `auto` mode. Select `execution_mode = "buildkit"` explicitly when
these requirements cannot be met. A local tag inspection is not evidence of
the image a remote builder will consume.

```toml
[[target]]
name = "service_image"
kind = "dockerfile_image"

[target.attrs]
builder = "container-builder"
tag = "service:latest"
platform = "linux/arm64"
build_args = { MODE = "release" }
```

When `srcs` is empty, Struo infers every local file and symbolic link that the
build context can expose, including hidden paths. It also adds the Dockerfile
and the effective [Docker ignore file](https://docs.docker.com/build/building/context/#dockerignore-files)
automatically. Dockerfile-specific ignore files take precedence over the
context's ignore file, matching Docker behavior.

Inference prunes simple literal ignore paths before walking the context. An
exception with a literal first path component prevents pruning under that
component, not elsewhere. An exception without a known first path component
disables pruning. `**/<name>` exclusions are pruned only when there are no
exceptions. BuildKit applies the remaining rules during the build, so complex
rules can still cause extra rebuilds in Struo.
Workspace runtime directories named `.struo` are always excluded so outputs
never become their own inputs.

Empty directories do not participate in the inferred input set yet. Declare a
placeholder file when a Dockerfile must copy an otherwise empty directory.

Set `srcs` only when a smaller, manually maintained input set is worth the
precision. Struo still adds the Dockerfile and effective ignore file. Dockerfile
actions use an input-only workspace view, so an explicit set must cover every
local context file the build may read.

The rule rejects multiple values in `platform`; one target describes one
exported platform. Selecting `network = "host"` also grants BuildKit's matching
host-network entitlement.

Dockerfile actions are not stored in the Struo action cache by default because
image tags, package registries, and network instructions may change without a
source edit. BuildKit still reuses its own layer cache. Set `cacheable = true`,
`pull = false`, and an explicit `platform` with a container or remote builder
only when every remote input is immutable, such as base images pinned by digest
and network access disabled. Every base image of a built stage must be pinned
by digest; analysis fails otherwise.
Open Container Initiative export requires a Docker Buildx builder that
supports archive export.

When the selected builder supports direct export, both archive formats are
written without loading the image into the Docker engine. The built-in Docker
driver cannot write an archive directly, so Docker output falls back to
loading and saving the requested tag. That compatibility path uses shared
engine state, leaves the loaded image behind, and always bypasses the Struo
action cache. Use a container or remote builder when builds sharing the same
tag may run concurrently.

Set `export_cache = true` to export all intermediate BuildKit layers as a
declared `layer_cache` directory alongside the archive. Struo stores and restores
that directory with the other outputs when action caching is enabled. Another
image target can import it through a `caches` dependency:

```toml
[[target]]
name = "base_image"
kind = "dockerfile_image"

[target.attrs]
execution_mode = "buildkit"
dockerfile = "Dockerfile.base"
builder = "container-builder"
export_cache = true

[[target]]
name = "service_image"
kind = "dockerfile_image"

[target.dependencies]
caches = ["base_image"]

[target.attrs]
execution_mode = "buildkit"
builder = "container-builder"
```

The dependency must enable `export_cache`. Its cache directory is an explicit
input to the consuming action, so it is available in the isolated execution
workspace. Struo stages the build definition with the effective ignore rules
and a final exclusion for runtime directories, so `COPY .` cannot include
imported caches. BuildKit decides which layers match the consuming Dockerfile.
Layer exports include intermediate stages, but do not include the mutable
contents of Dockerfile `RUN --mount=type=cache` mounts.

Use `cache_from` and `cache_to` lists of registry image references to share
layers between independent builders, for example
`cache_from = ["registry.example.com/service:build-cache"]`. Exports use
`mode=max` to retain intermediate stages. Registry publication requires the
builder's registry credentials. `cache_to` cannot be combined with
`cacheable = true` because a Struo cache hit would skip publication.

Select an existing [remote BuildKit builder](https://docs.docker.com/build/builders/drivers/remote/)
with `builder` to execute Dockerfile instructions remotely. The Buildx client
transfers declared context inputs to that worker and returns the archive,
metadata, and optional layer cache to Struo. Remote builder provisioning,
authentication, and worker resource limits are managed outside the target.
Struo budgets the local client process; it does not control the remote worker's
memory budget.

## Lint Target Kinds

A lint target declares the reserved `struo_lint_info` provider and generic
lint verb:

```python
providers = ["struo_lint_info"]
verbs = [verb("lint", ["default", "lint_results"])]
```

Its `lint_info` record names the analyzer, requested source scope, command,
portable report path, normalized result path, native artifacts, logs, and
execution policy. The report uses
[Static Analysis Results Interchange Format](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html).
Tool-specific invocation and native configuration remain in the target kind.
The Rust execution and result layers stay ecosystem-neutral.

`struo query module-contract --format json` returns a complete `lint_starter`,
matching target and adapter starters, and a normalized result example. See
[Custom lint target kinds](/reference/modules/linting) for a complete direct
reporter, native report conversion, validation, execution, and cache
verification workflow.

## Script-backed Test Target Kinds

### Fresh Inventory and Coverage Selection

A target kind can declare `verb("test-discovery", ["test_inventory"])`
and return a `test_inventory` provider containing a workspace-relative JSON
output path. Its discovery action must collect the current native inventory,
without relying on a previous test report. The bounded output has this shape:

```json
{"schema":"struo.test_inventory.v1","target":"tests","units":["opaque-unit-id"]}
```

Unit IDs must be unique and match normalized result case IDs. Use an uncached
action for collection when native registration depends on runtime state.
Discovery runs inside the command's resource budget.
The built-in pytest kind uses native collect-only discovery, preserving its
ignore rules and source boundaries without executing test bodies. Collection
errors cannot publish a complete inventory.

The optional `coverage_selection` provider opts a target into coverage history:

```python
"coverage_selection": {
    "inputs": test_and_configuration_paths,
    "tool": collector_name,
    "tool_version": collector_version,
    "platform": platform,
    "configuration": collector_configuration,
    "test_sources": test_file_paths,  # optional
    "suite_separator": "::",           # optional
    "tracked_inputs": workspace_files, # optional
}
```

`test_sources` lists the target's test files. They are excluded from the
tracked files, and an observation reports a test file it ran as an `is_test`
file carrying only its hit lines and its `executable_lines` count, so a change
to it selects only the units that ran it. `suite_separator` names how the
runner nests units: after the target prefix, a unit splits at the last
separator into a suite and a name on Tuist. Declare the same value in the
normalized results' `runner.metadata.suite_separator`. Without it, the whole
unit is the name and no suite is reported. `tracked_inputs` lists
workspace-relative files outside the target's inputs whose change can affect
any of its tests, such as a lockfile or a toolchain pin; they need not exist,
so adding one is a change too. Alongside them and the target's uninstrumented
inputs, every file graph loading read is tracked, other than a target's
instrumented or test files.

Struo hashes the graph, module implementation, contract, contents of `inputs`,
canonical target and current inventory into a versioned history scope. Include
test sources, data, native configuration and relevant inherited environment
identity. Do not include production-source contents: those are the changes
that coverage selection evaluates. The producer must report complete isolated
per-unit `coverage_evidence` and a separate instrumented-file universe in
`coverage.files`. Aggregate target coverage cannot substitute for unit evidence.
Built-in collectors use these same generic contracts. A collector must not
promote suite or target aggregates to constituent case evidence.
An atomic native invocation can be a unit when discovery, exact execution and
normalized case identity all describe that invocation. Report one observation
for that unit, never one copy for each native case it happens to execute.
Bind test-registration inputs to its scope and require a successful complete
native invocation before reporting complete evidence.

Native integration seeds can forward this opt-in to the test kinds they
generate. Cargo keeps each test crate's own sources as registration inputs;
SwiftPM and Xcode instrument the reachable product dependency closure. Bazel
uses one atomic native rule invocation and requires a fresh build-event result,
complete native JUnit summary and combined LCOV instrumentation. These are
target-kind contracts, not ecosystem branches in the shared selection policy.

`struo query module-contract --format json` returns a complete `test_starter`
for a project-local script-backed test kind, a matching
`test_target_starter`, and a `normalized_test_result_example`. The starter
resolves its host tool, invokes a package-relative adapter directly, declares
all inputs and outputs, and passes exact unit filters from
`ctx["test"]["filters"]`.

A test target declares the `struo_test_info` provider and the generic test
verb:

```python
providers = ["struo_test_info"]
verbs = [verb("test", ["default", "test_results", "logs"])]
```

Its implementation returns `test_info` with this shape:

```python
{
    "schema": "struo.test_info.v1",
    "target": ctx["label"]["id"],
    "runner": {
        "type": "scripted",
        "display_name": "Script-backed test",
        "metadata": {},
    },
    "command": {"argv": argv, "env": {}, "cwd": "."},
    "outputs": {
        "results": results,
        "logs": [log],
        "native_results": [],
        "coverage": [],
    },
    "listing": {"supported": True, "strategy": "normalized_results"},
    "filtering": {"case_filtering": "runner_args"},
    "sharding": {"supported": True, "granularity": "file"},
    "retries": {"supported": False, "default_attempts": 1},
    "execution": {
        "cacheable": True,
        "timeout_ms": None,
        "run_from_workspace_root": True,
    },
    "labels": [],
    "metadata": {},
}
```

The built-in pytest, Ruby Specification, Minitest, Vitest, and Jest runners
provide a private `HOME` below their test output directory, including the batch
directory for batched execution. It resolves to an absolute path at execution
time through `execution_path`, so tools can expand `~` without embedding a
checkout location in the action identity. Explicit `env` values take precedence
over inherited values and these defaults.

The built-in Vitest and Jest kinds default to `unit = "case"`, which requires
unique file and full-name identities for exact selection. An unfiltered run
with duplicate identities falls back to one `<target>::suite` result and
retains all assertions in its native JSON output. Explicit `unit = "suite"`
always uses this whole-target mode. Native assertion counts are exposed in
`runner.metadata.native_summary`. Suite mode disables listing, filtering, and
sharding; native failures still fail the suite. Explicitly filtered runs reject
duplicate identities rather than silently broadening the selection.

Normalized results may set the optional boolean `selection_supported` to
`false` when the observed inventory cannot be selected exactly. Manifest
derivation then restricts listing and sharding to unsupported, filtering to
`unsupported`, and granularity to `target`. The scheduler keeps the entire
target as one batch. Omission preserves the provider's declared verbs;
`true` cannot enable verbs the provider does not declare. This
restriction is retained with cached results and participates in manifest
identity, without changing action identity based on test output.

The built-in pytest kind uses native directory collection restricted to its
declared source files. Native ignore rules run before exact case selection,
so filtered execution cannot re-include a module ignored by `collect_ignore`.
Configuration discovery uses the declared source paths before directory
collection, preserving package-local settings. The source boundary wraps native
ignore hooks, so a hook returning `False` cannot admit undeclared test files.
Declare collection configuration, including nested `conftest.py` files, in
`config` or `data` to keep discovery and action inputs complete.

Mix tests preserve the original package cwd by default. The explicit
`elixir_test.staged_workspace` option, also exposed as
`mix_workspace.test_staged_workspace`, prepares a fresh private cwd from declared
files and copied native application trees. It retains compiled source locations,
rejects symbolic links and shell setup, and is not a security sandbox.
The shared Kotlin and Android JVM runner reports method- and class-level
`org.junit.Ignore` and `kotlin.test.Ignore` annotations as skipped without
initializing ignored suites or invoking ignored methods. Public inherited test
methods run on concrete suites, with overridden methods selected once. Existing
non-public methods declared on the concrete suite remain discoverable.

`kotlin_jvm_library`, `kotlin_jvm_binary`, and `kotlin_jvm_test` also accept
Java-only `srcs`, compiling them directly with `javac`. When a target mixes
Java and Kotlin, `kotlinc` reads the `.java` files for symbol
resolution, then a separate `javac` action compiles them against the Kotlin
class tree, a tree copy merges both trees, and `write_archive` packages
libraries as deterministic ZIP archives. Each step is a declared,
cacheable action. A `kotlin_jvm_test` with only Java sources runs `javac`
directly and discovers tests from its output. `java_import` exposes prebuilt
archives through the same `transitive_compile_jars` and
`transitive_runtime_jars` fields as other Java library providers. Absolute host
archives are snapshotted with `materialize_host_file`, so cache identity
follows their contents.

`kotlin_jvm_library.manifest` optionally supplies a package-relative JAR manifest.
`resource_dirs` packages the contents of package-relative directories at the
JAR root. `versioned_java_sources` maps Java releases to source globs. Each
group compiles against the base class tree with `javac --release` and lands
under `META-INF/versions/<release>` in a multi-release JAR. Set the base
release with `jvm_target` rather than a compiler-level override in `javac_opts`.
For a versioned `module-info.java`, set `java_module_name` to the name in the
descriptor. Struo patches the base classes into that module and places the
own JARs of `java_module_deps` on the module path, followed by the Kotlin
standard library. Other compile JARs remain on the classpath. The role is
compile-only; declare a runtime edge separately when needed.
Resource directories cannot contain symbolic links, a manifest, or entries
under `META-INF/versions/`. `affected-tests` retains the declared resource
roots and source globs so deletions still select consumers. Kotlin JVM
per-test coverage does not support first-party multi-release JARs.
These attributes use a declared classes tree and a separate archive action
with fixed timestamps. The `jar` attribute overrides the JDK archive tool.
Without these attributes, the existing archive path is unchanged. Kotlin JAR
packaging and Android JAR/AAR packaging and APK additions use fixed ZIP
timestamps with JDK 17 or newer.

Android target kinds discover installed release SDK platforms with integer or
major/minor versions, including API 37.0. Automatic selection compares these
versions numerically and excludes preview and canary platforms. An explicit
`compile_sdk = 37` uses the integer platform when installed, otherwise the 37.0
platform. Resource linking still uses the integer API level for the default
target SDK, and action cache identities include the selected platform version.

`kotlin_jvm_test.test_framework` and `android_local_test.test_framework`
default to `reflection`. Set either to `junit4` for native JUnit 4 lifecycle,
rules, assumptions, expected exceptions, and `@RunWith` dispatch, including
parameterized and Robolectric runners. Supply JUnit and its dependencies through
runtime dependency providers or Android's explicit classpath attributes. The
generated runner compiles against that classpath, with package-relative jars
declared as action inputs. Native outcomes retain per-case normalized results
and exact class or method filtering, including parameterized case names.
Aggregate suites own their child classes instead of rerunning them independently;
class-only suite filters select their descendants, and malformed annotated test
methods surface as native initialization failures. A class-level `@Ignore`
expands to one skipped case per test method or parameterized case. Existing convention-based
test behavior is unchanged. Prepare custom-runner SDK and configuration inputs
explicitly; undeclared runtime downloads are not covered by the action cache.
Both test kinds also accept `junit5`, which runs every JUnit Platform
engine on the runtime classpath through the Platform launcher, which must be
declared there. Parameterized and dynamic invocations report as
`Class.method[n]`, and class-level failures as `Class.classMethod`.

Nx output declarations describe potential paths or patterns, not required
products. Runnable tasks cache a declared snapshot and manifest of existing
matches, then restore them through deferred copy actions. Missing matches are
valid; ordinary action outputs remain required. The resolver traverses
task-less upstream projects, runs package scripts from their project directory,
and honors command argument forwarding. Generated `node_modules/.vite` caches
are excluded from task inputs. Plugin executors remain unsupported.

`cmake_project` and `cmake_test` bypass native configure/build caching because
CMake can select external compilers and toolchains outside declared inputs.
Product staging remains content-addressed. `cmake_test` rejects relocated
execution and runs tests uncached. Its optional `test_targets` selects explicit
native CMake targets through `cmake --build` instead of CTest. Empty defaults to
CTest with `--no-tests=error`; there is no automatic fallback. Both modes report
one normalized suite and retain logs. Only CTest declares native JUnit results;
custom targets own discovery and test exit status. Its positive `timeout_ms`
bounds the suite and retains normalized failure on timeout. Case listing,
filtering, and sharding are unsupported. Its
declared job count also bounds nested CMake builds and reserves the corresponding
action resources.

Native CMake discovery lists project-defined interface libraries reported by the
File API as logical `cmake_target` nodes. They expose names and types, not link
providers or source ownership. CMake 4.5 or later is needed to discover interface
libraries without sources.

The provider may also return `test_discovery_inputs`, a list of
workspace-relative files whose contents can change discovered unit
identifiers. Struo fingerprints those files before reusing a manifest. When the
field is absent, Struo conservatively fingerprints the provider's complete
`affected_inputs` list. Use `affected_input_patterns` for workspace-relative
globs that select affected tests even after an input is deleted. Keep concrete
files and directory roots in `affected_inputs` for portable fingerprints.

For location-independent portable replay, a provider may also return
`portable_test_configuration`, an object containing all resolved configuration
and environment that can change discovery, plus semantic tool version or
toolchain identities. The shared `_portable_test_configuration(ctx,
tool_attributes, tool_identity, env)` helper includes source patterns and every
target attribute except the explicitly named tool-location attributes. Include
resolved inherited environment values in `env`. Do not omit behavior-changing
attributes or replace tool identity with a display label. Only installation
locations may be excluded; workspace-owned runner programs and dependencies
must remain declared inputs. Struo also binds dependency inputs, source contents
(following symbolic links), the effective workspace configuration, and loaded
module implementations. Without this object, replay binds complete target and
provider metadata and does not guess which host paths are irrelevant.

The latest complete discovery records a separate portable fingerprint. Portable
export falls back to a whole-target batch when that binding is absent or stale.
Filtered execution never refreshes complete discovery. Workers validate the
exported inventory and full batch partition before selecting assigned IDs;
file fixtures cannot be subdivided through portable replay. See the
[portable execution contract](/guide/graph/testing#replay-saved-plans-on-ci-workers).

The adapter writes [JavaScript Object Notation](https://www.json.org/json-en.html)
results below the target test directory. When `ctx["test"]["batch_id"]` is
present, the adapter must add `batches/<batch_id>` to that directory before
declaring its result, log, and native-result paths. This prevents concurrent
batches of one target from overwriting each other. Struo merges the batch
records into the target's canonical result after the schedule completes.

```json
{
  "schema": "struo.test_results.v1",
  "target": "tests/example",
  "runner": {"type": "scripted", "metadata": {}},
  "status": "passed",
  "summary": {
    "total": 1,
    "passed": 1,
    "failed": 0,
    "skipped": 0,
    "flaky": 0
  },
  "cases": [{
    "id": "tests/example::case-name",
    "name": "case-name",
    "suite": "tests/example",
    "status": "passed",
    "attempts": [{"status": "passed"}],
    "runner_metadata": {}
  }],
  "artifacts": {"logs": ["<declared-log>"], "native_results": []}
}
```

Case identifiers are stable target-qualified semantic names. Declare
`case_filtering = "runner_args"` only when every requested identifier is
translated exactly into the native runner invocation. For a nonempty exact
request, normalized `cases` must contain exactly the requested IDs, each once,
and `summary.total` must equal the observed case count. Reporting additional
cases is not accepted as successful exact filtering. Parameterized cases need
distinct discovered IDs; setup diagnostics belong in runner metadata or
artifacts, not additional case identities. Otherwise declare `unsupported`.

Set `sharding.supported` only when exact filtering and batch-isolated outputs
are both implemented. `granularity = "file"` groups all discovered cases with
the same `file` value into one batch. `granularity = "case"` creates one batch
per stable unit. `granularity = "target"`, an absent manifest, or a stale
manifest keeps the whole target as one batch. Batch identity depends on the
target and semantic unit identifiers, not the worker count.

A failed or incomplete runner exits unsuccessfully and writes a
matching failed result when possible. A successful host process status must
never turn a runner crash or missing successful terminal record into a pass.
Struo validates this complete record before it derives discovery data or marks
a scheduled batch as successful. A malformed runner, summary, attempt, or
artifact record fails an exact batch instead of being accepted as partial
evidence. A successful exact batch also requires a completed execution record,
a passing result status, no reported failing cases, and a batch-owned result
path. For exact requests, use the shared `_test_output_dir(ctx)` helper for
results and their companion artifacts. It selects
`<build_dir>/test/batches/<batch_id>` when `ctx["test"]["batch_id"]` is set and
`<build_dir>/test` otherwise. Explicit unit requests require this isolation even
when automatic sharding is disabled. A nonzero process exit always fails
regardless of existing result files.
Whole-target runners may omit normalized results, but they cannot advertise
exact execution without them.

A complete-target plan must cover every unit in the current manifest with
non-overlapping batches. Explicit unit and batch requests intentionally cover
only their requested scope and never replace complete discovery. The adapter
owns inventory completeness: declared discovery inputs must include every
input that changes test registration, and failed or incomplete collection must
not be reported as a successful complete run.

## Authoring Target Kinds

Keep ecosystem behavior within its target kind. A target kind can understand a
compiler, package manager, binary format, or platform naming convention while
still exposing the same target schema, action, and provider contracts as every
other kind.

Provider records are the cross-target kind contract. Prefer small, typed,
documented fields such as output paths, transitive inputs, flags, and
metadata. Avoid making consumers branch on a dependency target kind.

### Artifact providers

Expose `verb("artifact", ["default", "artifact"])` and declare the
`struo_artifact_info` provider to support export and publication. Return:

```python
{
    "artifact_info": {
        "schema": "struo.artifact_info.v2",
        "automatic_publication": False,
        "artifacts": [{
            "name": "product",
            "payloads": {"content": {"path": output, "media_type": "application/zip"}},
            "interfaces": {},
            "selectors": {"os": "linux", "arch": "aarch64"},
        }],
    },
}
```

Each payload must be an exact declared output file inside the workspace,
including after symlink resolution. Package directories with `write_archive`.
A payload declared with `"optional": True` is left out of the exported
artifact when its output file is empty, and so is every top-level interface
`spec` entry whose key ends in `_payload` and whose value is that payload's
name. Use it for content an action
planner only discovers while it runs, such as an application icon, and write an
empty file when there is none. An interface's own `payload` must not be
optional.
Artifact and payload names use 1 to 128 ASCII letters, digits, dots,
underscores or hyphens. A provider exports 1 to 128 artifacts, each with 1 to
128 payloads and at most 32 interfaces and 32 selectors. Provider metadata
and each exported metadata document are limited to one mebibyte.

The built-in `artifact`, `apple_application` and `android_binary` kinds export
one member named `product`. Native target names do not become restricted
artifact identifiers.

`automatic_publication` defaults to `False`. Setting it to `True` approves the
entire exported closure, not one interface or payload, for opted-in build
publication. It requires `struo.artifact_info.v2`; v1 remains accepted without
automatic approval and rejects `automatic_publication = True`. Producer approval
does not authorize a destination. Workspace `publish_on_build` policy and local
authorization through `struo artifact publish <target> --allow-on-build` are also
required for remote build publication. Explicit export and publication remain
available without producer approval for automatic publication.

Interfaces map namespaced versioned identifiers to
`{"payload": "content", "spec": {...}}`. The payload must exist. Unknown
interfaces are retained without executing anything. The producer validates
contract semantics, including runtime closure and platform compatibility.
Selectors are explicit variant facts, not inferred from names or workers.

Declare packaging actions only for `ctx["verb"] == "artifact"` when
ordinary builds should not create distributable packages. Publication runs
outside the cached action graph, including when packaging is a cache hit.
Build publication starts only after all requested builds succeed. A remote
receiver retains the set, all member manifests and all payloads. Publication
intent and verified receipts are separate from immutable artifact identity.
See [Artifacts](/guide/infrastructure/artifacts) for content
identity, consumer responsibilities, configuration and adapter limits.

Use `toolchain_identity` for tool versions, resolved compiler paths, platform
tool selection, generated file contents, and other non-source inputs that
should invalidate cached actions. Do not log secrets or place secrets in
arguments, provider records, or action metadata.

When adding a public target kind, make it discoverable through `struo query
target-kinds` and `struo query schema`, provide at least one starter example,
and keep the schema, docs, and examples in sync.
