# `zig_dependencies`

Imports the pinned package graph from `build.zig.zon` and exposes selected direct packages as one Zig dependency set. Struo reads each package's dependencies and schedules acquisition separately. Native `zig fetch` acquires and verifies one specified source; it does not choose or recursively resolve the graph.

Graph discovery is experimental. Read-only queries and affected-test selection require valid retained definitions and loading evidence; cold or stale graphs fail rather than running acquisition. Builds never rewrite `build.zig.zon`. Use `zig_dependency_update` to propose changes, then explicitly validate and apply the source transaction.

## Attributes

| Attribute | Type | Required | Default | Meaning |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `build.zig.zon` | Package-relative root Zig package manifest |
| `resolver_inputs` | list of strings | no | `srcs` | Package-relative text globs supplied to the resolver |
| `vendor_dir` | string | no | `zig-pkg` | Native source directory; another value selects a manually maintained vendor tree |
| `packages` | list of strings | no | empty | Direct aliases needed by this set, including explicitly selected lazy packages; empty selects eager direct dependencies |
| `package_paths` | map of strings | no | empty | Overrides from dependency alias or content multihash to a local source directory |
| `module_paths` | map of strings | no | empty | Overrides from dependency alias or content multihash to its public root module |
| `package_deps` | map of string lists | no | empty | Extra Zig module targets a package imports, keyed by dependency alias or content multihash |
| `zig` | string | no | `zig` on `PATH` | Zig compiler used to acquire and verify specified packages |

The resolver maintains typed internal root-package and lazy-alias attributes.

## Providers

- `zig_dependency_set`

Zig binary, test, library, and configured targets accept this provider through their normal `deps` field. The set exposes selected packages directly declared by the root manifest. Transitive edges remain attached to the generated package targets.

## Example

```toml
[[target]]
name = "zig_dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon"]

[target.attrs]
packages = ["math"]

[[target]]
name = "tool"
kind = "zig_binary"
srcs = ["src/**/*.zig"]
deps = ["zig_dependencies"]

[target.attrs]
main = "src/main.zig"
```

## Acquisition and readiness

Each selected pinned source becomes a [`zig_package_source`](/reference/prelude/zig_package_source) target. Its immutable output retains the native `zig-pkg/<hash>` shape beneath the target's output directory. It does not populate the workspace's native store. After verification, Struo reads that package's manifest, declares its children and exposes its module. A consumer can compile once its own closure is ready, without waiting for unrelated dependency sets. Use separate `packages` selections for independent consumers; depending on an aggregate of every direct dependency still waits for all of them.

Within a selected set, generated packages whose complete dependency closure has no lazy declarations can become available before unrelated downloads finish, subject to resource admission and the partial-discovery allowance. Packages with lazy declarations, and packages that depend on them, wait for shared discovery to settle so an eagerly required package can enable the correct lazy aliases. A consumer depending on the aggregate set still waits for every selected root.

Aliases share acquisition when both URL and pin match. Different mirror URLs have separate acquisition identities, but verified packages with the same pin, module and options retain one compiler module identity. Acquisition keys include the source URL and Zig tool identity; URL-independent or compiler-installation-independent cache reuse is not promised.

Lazy dependencies are not fetched unless selected through `packages` or required eagerly elsewhere. An already required package may also be exposed under a lazy root alias when its selected module matches. Explicitly select a lazy alias when its build file exports a different module or needs a different `module_paths` override. Struo does not execute arbitrary `build.zig` code to discover lazy uses.

Existing `zig-pkg` trees can supply acquisition bytes but are rehashed even when their manifests are in `resolver_inputs`. Manually maintained vendor trees remain readable without native verification and keep distinct physical module identities. Include local manifests and build files in `resolver_inputs`. Local `.path` dependencies and relative `file://` archives resolve from the declaring manifest. Inside a fetched package they must remain within its verified source tree and retain that producer dependency. Contained path packages derive logical identity from the verified owner hash and normalized relative path, so mirror locations do not split their Zig types. Use `package_paths` for an explicit local source layout override.

A URL without a hash fails with a `zig fetch <url>` repair: add the printed hash to that entry. Zig 0.16's `--save` does not add a missing hash to an existing entry. Fetched bytes whose native hash differs from the pin cannot satisfy the declared output, so acquisition fails before a successful cache result is published.

## Module selection

A package's public module is the one its `build.zig` exports with `addModule` under the dependency alias or package name, when that call gives a literal `root_source_file`. Otherwise the default is `src/root.zig`. If several modules are exported and none matches, or the selected root is computed, Struo asks for a `module_paths` entry. Fetched build files are read from verified producer outputs; include local build files in `resolver_inputs`.

Packages without `build.zig.zon`, whose content hash starts with `N-V-`, get source acquisition targets but no invented Zig module. Their files need an appropriate consumer, such as a `c_library`.

When `build.zig` attaches a module with `addOptions` or `addImport` that is not itself a package, declare that module as a target, often [`zig_options`](/reference/prelude/zig_options), and list it in `package_deps`:

```toml
[target.attrs.package_deps]
websocket = ["websocket_options"]
```

## Inputs and limits

Each generated package declares its complete source tree as a build input, including non-Zig assets read through `@embedFile`. Fetched source ownership is also exposed through package metadata. Affected-test selection reuses the settled graph only while its evidence remains valid. Per-package cache hits alone do not establish per-entry precision for changes to the root manifest.

Path identity uses the normalized source root, so the same relative spelling in two parents cannot collapse distinct packages. Distinct package contexts are bounded at 10,000. Experimental deferred discovery separately permits 1,024 full-snapshot requests and 1,024 partial-snapshot requests per session, including scheduled work. When the partial allowance is exhausted, discovery waits for complete producer frontiers. For the same selected graph and acquisition results, Zig's cumulative traversal needs no more full discovery rounds than the previous all-producer traversal. Cancelled and retried scheduled attempts still consume the session allowance. The full-request limit can be reached before the package limit. This is not support for 10,000 fetched packages.
