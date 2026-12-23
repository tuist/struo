# Build dependency inventory

Status: accepted; client implemented, provider implementation pending

Infrastructure event services can advertise `dependency_inventory.v1` to receive
the selected dependencies of a build. The contract extends the authenticated
`once.events.v1.RunEventService`; it introduces no provider-specific endpoint.
The client does not query an advisory service or change build success.

## Negotiate before collecting

`ServerCapabilities.supported_features`, field 13, contains optional extensions.
The client freezes its first successful capabilities response for the run,
including reconnects. An absent feature, failed preflight, or timeout disables
inventory collection and transmission. Existing servers need no changes until
they opt in. A server must advertise this feature only after it can store and
project the new events, not merely decode them.

The existing project routing, authorization, run IDs, sequence numbers, durable
acknowledgements, replay, byte limits, and loss reporting apply unchanged.
Acknowledgement confirms ingestion, not vulnerability scanning.

## Inventory follows the selected root

`RunEvent` adds these payloads:

| Tag | Message | Meaning |
| ---: | --- | --- |
| 22 | `DependencyInventoryChunk` | `scope_id`, zero-based `chunk_index`, repeated dependencies |
| 23 | `DependencyInventoryCompleted` | `scope_id`, `chunk_count`, `dependency_count`, state and coverage |

One inventory describes one root/capability within a run. Its opaque `scope_id`
is currently `<capability>:<canonical target>`. Consumers must store the full
string and must not parse it. Different roots can select different versions
or disjoint dependency sets; the run view may union their native identities.
The client currently sends one dependency per chunk, but consumers must accept
multiple dependencies. Completion precedes the terminal run event when the
producer reaches completion. Cancellation or an interrupted producer may omit it.

Selection includes transitive build inputs, build dependencies and host tools
that the selected dependency closure reaches. It excludes definition/acquisition
gates, unrelated roots, prefetched packages and unselected development
dependencies. This is build-input evidence, not a deployment SBOM or proof of
runtime reachability. Only resolvers that emit inventory metadata have coverage.
Built-in producers cover Cargo, JavaScript lockfiles, Gradle/Maven, Mix,
settled SwiftPM selections, Go import closures, Zig packages and selected Bazel
repositories. Installed Nx/Turbo packages, CocoaPods and unattributed Apple
prebuilt imports provide partial inventories. Opaque native execution reports
incomplete coverage as described below.

The client retains inventory snapshots in whole-build receipts and recollects
legacy receipts that lack a supported snapshot when the server requests the
feature. Deferred and retained target graphs preserve resolver metadata. Action
execution and cache hits produce the same selected package set. Reporting does
not add fields to action identity or action execution fingerprints.

## Native identity is independent of advisory lookup

`ResolvedDependency` contains:

| Field | Contract |
| --- | --- |
| `namespace` | Nonempty resolver-owned identity namespace. Rust does not interpret it. |
| `name` | Exact nonempty package name. |
| `version` | Exact resolved version, never a range; empty for unversioned sources. |
| `source_id` | Exactly 32 bytes: SHA-256 of the resolver's versioned, credential-free canonical source identity. |
| `revision` | Exact resolved revision when available; otherwise empty. |
| `osv` | Optional `OsvCoordinate` with nonempty `ecosystem`, `name`, `version`. |
| `declared_license` | Optional `DeclaredLicense`, field 7, negotiated separately as described below. |

The native key is `(namespace, name, version, source_id, revision)`. The client
deduplicates identical keys, including host/target twins, while preserving
different versions and sources. Conflicting OSV coordinates for one key invalidate
completeness. The string fields are bounded to 1,024 UTF-8 bytes each and contain
no control characters. The client never truncates an identity to make it fit.
Source fingerprints distinguish provenance; they do not authenticate the client
or conceal guessable registry identities.

Starlark owns identity canonicalization and mapping to advisory databases. Cargo
normalizes crates.io index aliases, fingerprints private registry/Git/path sources,
and excludes workspace members. It strips URL credentials, queries and fragments
before fingerprinting; the Git revision has its own identity field. Only a
graph-acquired public crates.io source with its selected checksum receives a
crates.io OSV coordinate. Private registries, Git/path packages, vendored
snapshots and configured source replacements remain inventory records without
that coordinate.

For example, an OSV coordinate
`{"ecosystem":"crates.io","name":"serde","version":"1.0.228"}` maps to
the [OSV query API](https://google.github.io/osv.dev/post-v1-query/) request:

```json
{"package":{"ecosystem":"crates.io","name":"serde"},"version":"1.0.228"}
```

The initial contract supports package/version lookups. It does not instruct
servers to guess a public coordinate from a native package name, or to treat an
unmapped package as free of vulnerabilities.

## Declared licenses are optional reporting metadata

Servers advertise `dependency_inventory.declared_license.v1` alongside the base
inventory feature to accept `ResolvedDependency.declared_license` (field 7).
The client freezes both decisions for the run, including reconnects. Without
both advertisements it omits field 7, preserving compatibility with providers
that reject unknown fields. Providers must deploy compatible ingestion and
projection to every replica before advertising the extension.

`DeclaredLicense` contains `declaration` (string, field 1) and `provenance`
(string, field 2). Each must contain a non-whitespace character, be at most
1,024 UTF-8 bytes, and contain no Unicode control characters. The declaration
is the exact resolved package metadata string. Preserve its whitespace,
SPDX `AND`, `OR`, `WITH`, and parentheses; do not split it into an unordered
license list, normalize it, or claim it is a validated SPDX expression.
Provenance is a resolver-owned metadata locator without source URLs or absolute
paths. The containing native identity binds it to the selected source and version.

Cargo reports the resolved `package.license` value from package metadata,
including inherited declarations and private registry, Git and path packages.
Its provenance is `Cargo.toml#package.license`. npm reports a string declaration
from the exact pinned package entry with provenance
`package-lock.json#packages.license`, including private sources. It does not
borrow declarations across versions or sources, or choose one when identical
package pins have conflicting lockfile declarations. Installed JavaScript
manifests and CocoaPods podspecs can also report declarations from the selected
installed metadata. Other resolvers leave the field absent. No separate registry
lookup or license-file detection is performed. A license-file path alone is not
a declared license expression.

Missing, blank, malformed, conflicting or unavailable declarations mean
**Not reported**, not unlicensed, permissively licensed or compliant. Invalid
optional metadata does not discard the dependency identity. The transport omits
the license if it cannot fit the negotiated event limit without truncation.
License metadata stays outside native identity, OSV inputs and action identity,
and survives receipt replay. Conflicting declarations for one native identity
are suppressed without changing dependency completeness. Reporting never gates
a build; any future license-file evidence or policy enforcement needs a separate
contract.

## Complete refers to stated resolver coverage

Completion state is `UNSPECIFIED = 0`, `COMPLETE = 1` or `INCOMPLETE = 2`.
Coverage entries contain `resolver_id`, a 64-character SHA-256 fingerprint
identifying a resolver instance, and `resolver_family`, its versioned selection
and mapping contract. The built-in families are `cargo.v1`, `javascript.v1`,
`gradle.v1`, `mix.v1`, `swiftpm.v1`, `go.v1`, `zig.v1` and `bazel.v1`.
Partial adapters use `javascript-installed.v1`, `cocoapods.v1`,
`apple-prebuilt.v1`, `cmake.v1`, `dockerfile.v1` and `react-native-native.v1`.
Completeness concerns only these instances within this selected root. It does
not claim coverage of other toolchains, vendored code, compiler components or
undeclared inputs.

Resolver records can set `complete = "false"` to preserve a known coverage
gap even when other resolvers in the same selected build report all their
packages. Missing or `"true"` values permit completeness; other values make
collection incomplete. This folds into the existing completion state and does
not change the provider wire format or require another capability.

Nx and Turbo report bounded installed-manifest inventories with partial
coverage and no public origin inference. CocoaPods reports exact-name installed
podspecs with partial coverage. Unattributed prebuilt Apple imports retain native
bundle identities without inferred versions. CMake, Dockerfile and delegated
React Native native execution emit incomplete coverage rather than a complete
empty package list. Bazel attaches repository identities only to selected action
inputs, outputs or owners and selected source-only outputs, including generated
external artifacts. Unidentified repositories make its inventory incomplete.

JavaScript maps integrity-pinned public npm tarballs; Gradle maps integrity-pinned
artifacts with an established Maven Central origin; Mix maps verified public Hex
acquisition; Go maps checksum-authenticated public proxy modules without
identity-changing replacements or private-source policy. SwiftPM and Zig
currently report native identities only. Ambiguous Gradle origins retain sanitized candidate origins and
integrity in their source fingerprint without a public mapping. Zig source-only
archives report their alias and no version. Legacy SwiftPM lowering without
settled pins is outside the stated coverage. Go reports only modules reached by
the selected import probe and uses the effective source identity for replacements.
These producers reuse the same wire messages and provider capability; servers
need no per-toolchain endpoint.

A server may accept an inventory as complete only when:

1. It receives a valid `COMPLETE` completion with nonempty coverage.
2. Chunk indices cover zero through `chunk_count - 1` exactly once after normal
   run/sequence replay deduplication.
3. It has `dependency_count` distinct valid native identities, without conflicting
   records, conflicting completion records or unknown mapping/schema versions.
4. No reported event loss could hide inventory records or another scope.

Identical transport retries are idempotent under run/sequence identity. Duplicate
chunks at different sequence numbers or conflicting terminal declarations do not
replace previously accepted inventory. Missing completion, absent feature data,
invalid records and unknown states mean unknown/incomplete coverage, never a
complete empty list. A covered resolver may legitimately report zero third-party
dependencies. Server project authorization applies to reads and writes alike.

Collection reserves memory through the build's resource pool. Exhaustion or
malformed resolver metadata marks collection incomplete. The client streams
bounded records through the existing backpressure and negotiated event/batch
limits. Oversized events create explicit transport gaps; loss or missing
completion must not produce a clean security result. Reporting remains best
effort and cannot fail compilation. A failed build may retain partial evidence.

## Servers own advisory evidence and rescanning

Servers can scan eligible coordinates asynchronously and deduplicate lookups
across builds. Store database identity, advisory IDs, scan time, and lookup
status separately from the immutable build inventory. Advisory data changes
without rebuilding or changing a cache key.

Distinguish pending, lookup failed, unsupported/unmapped, no known matches and
known vulnerabilities. Preserve positive findings if other queries fail. A
summary of no known vulnerabilities requires complete inventory for its stated
coverage and successful eligible lookups; show unscanned packages separately.
Neither an advisory match nor its absence establishes exploitability.

Server conformance cases include old clients, no feature advertisement, valid
empty coverage inventory, multiple roots, public/private same-name packages,
out-of-order/missing chunks, reconnect replay, conflicting duplicates, oversized
records, producer loss and interrupted builds. Deploy ingestion/projection before
advertising the feature. Struo's tests exercise an authenticated in-process
server; they do not verify any production provider's projection or OSV scanning.

## Enforced vulnerability checks need a separate capability

A vulnerability database can fit the infrastructure-provider model as an
optional advisory-check capability. It must reuse the inventory contract without
requiring cache, execution or analytics support. That capability is a follow-up,
not an implicit meaning of `dependency_inventory.v1`.

An enforced check must run before final build success, including whole-build
cache hits. Its result must distinguish findings, incomplete inventory, unsupported
coordinates and service errors. Configuration in `struo.star` should select the
provider and evidence-only versus fail-build policy, with explicit outage and
incomplete-coverage behavior. A future design must settle severity/exception
policy, deadlines, report persistence, and direct database versus scanning-service
protocols before adding configuration or an RPC. Asynchronous analytics delivery
cannot implement a synchronous build gate.
