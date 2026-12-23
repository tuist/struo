# `mix_dependencies`

Locked Mix dependency graph consumed by Elixir targets.

## Description

Struo evaluates `mix.exs` with Mix, then selects public Hex dependencies in
Starlark using the declarations and native `mix.lock`. Compatible pins retain
their versions and checksums. Missing or incompatible pins require signed
registry metadata; Struo acquires those records as graph actions and resumes
selection before publishing compilation targets.

Each selected Hex package has an independent acquisition target. Struo checks
its outer SHA-256, native inner checksum, package name and version, then extracts
the source into a Struo-owned output. Its compile target waits for that source
and its direct compiled dependencies, so an unrelated download does not delay
it. A selected package's dependencies can compile while its own source is still
downloading, even when those dependencies are not direct project dependencies.
Mix and Rebar compile private source stages with Hex offline; builds do not
populate the project's `deps/` directory.

Path manifests join the same solution through graph actions that evaluate
private workspace-relative source projections without resolving their children.
Struo walks the literal selected source directory and projects its files plus
declared supporting inputs, excluding generated state. Native path characters
such as `*` and `[` do not select other directories. It does not copy unrelated
workspace files into cacheable outputs. Struo expands dependency paths lexically
before checking the final workspace boundary, matching Mix without resolving
symbolic links. Literal Unix backslashes are unsupported and fail rather than
selecting a different package. A native manifest evaluation runs uncached and checks that
the declared projection produces the same declarations and serializable project
configuration, preserving native value types and map-key types. This includes
compiler paths, options and compiler selection. A mismatch fails with a
`resolver_inputs` repair instead of accepting an incomplete
dependency set or compiling with a different configuration.
Path compilation uses the same declared layout. Symbolic links are unsupported
in these source projections. Empty-directory context, location-dependent project
configuration and nonserializable project values are also unsupported.
Root and dependency metadata actions use uncached, read-only workspace execution
with network access denied and private scratch space. Unsupported hosts fail
closed. Automatic native-project discovery uses the same read-only policy at
the original project path. On Linux, Struo traces these metadata commands and
records every path they read, probed, listed or executed, so a settled graph
replays for read-only queries and affected-test selection without running
them; a change to any of those paths makes the query ask for a build first.
Toolchain probes are keyed by the Elixir and Erlang installation trees, the
inherited environment and, for the Hex repository probe, the Mix archives and
Hex configuration.
When `ERL_LIBS`, `ERL_FLAGS`, `ELIXIR_ERL_OPTIONS` or a similar runtime
variable points outside the installation, the probes run on every load and do
not establish replay authority. Other hosts keep running the metadata commands
and do not replay. Builds that each settle one environment, such as
`mix-dev-resolved` and then `mix-prod-resolved`, add to the same stored graph,
which replays once every environment is settled.
Include the root manifest, lockfile pattern and project-owned manifest helpers in
`resolver_inputs`. When that attribute is omitted, Struo uses `srcs` instead.
An absent lockfile is allowed on the public Hex path. Builds produce proposed
native lock bytes and a source-update document without writing `mix.lock`.
Automatic umbrella discovery uses one root-owned solution per environment even
when the lockfile is absent. Children share that solution for external and
non-sibling path dependencies; sibling applications keep first-party edges.
The generated proposal guards original manifest and configuration bytes,
declared supporting inputs, selected path-source bytes, observed absence and
directory membership, including files that block a potentially selected directory.
Resolver-input traversal preserves glob character classes containing separators.
The proposal also guards POSIX regular-file and directory permission bits. `edit sources --check`
validates without mutation; an explicit `edit sources` applies the candidate.
Ownership, ACLs and other host metadata are not guarded.
Executable manifests that depend on those observations,
undeclared files, time or external state remain unsupported. Projection comparison
does not prove that an arbitrary executable manifest reads only declared inputs.
Low-level manually declared proposal targets need their own semantic preconditions.

This adapter remains experimental. Legacy Hex pins without an outer checksum
request authenticated registry metadata before acquisition; Struo retains their
compatible versions and verifies existing inner checksums and child declarations.
Git declarations retain compatible native URL, commit and checkout-option tuples.
Missing pins resolve advertised branches, tags or HEAD through retained reference
actions; full commit references need no mutable reference observation. Annotated
tags select their peeled commits. Each selected commit is acquired into an
immutable source output, then its Mix or Rebar manifest is evaluated in private
scratch before the shared solution publishes compilation targets. Git subdirectories
retain the whole acquired repository during compilation, so project manifests and
Rebar scripts can read committed sibling files. The complete repository tree is a
compile input. Full commit IDs are normalized in the lock revision without changing
the declaration's checkout options. Rebar projects may provide `rebar.config.script`
without `rebar.config`, as native Mix allows.
Git dependencies with `submodules: true` acquire nested repositories at their
committed gitlink revisions. Native lock options retain the trailing
`submodules: true` entry, and nested source bytes participate in compilation.
Sparse checkouts, credentialed transports, Rebar source
overrides and regex requirements remain unsupported and fail explicitly.
Checked-in graph
snapshots use the materialized-source compatibility reader, which requires sources under
`vendor_dir`, normally `deps`, and uses native Mix convergence. Older manager
metadata retains native source inference and parent-manager inheritance.
Full native Git/Rebar compatibility still needs acceptance. Projects with locked
Rebar packages probe Rebar on every load and do not replay read-only queries.
Cross-checkout remote restoration covers pinned Hex and Git source trees with
independent HOME directories, the origin unavailable and a changed consumer build.
This does not establish portable compiled-package cache hits. Git acceptance also
covers local action-cache reconstruction after output and origin deletion.
Custom repositories and credentialed mirrors are unsupported on the
graph-acquisition path.

Graph acquisition requires an installed Hex archive. Struo reads native Hex
mirror, cache and offline settings, requires registry signature and repository
origin verification, and keeps credentials out of target attributes. Offline
builds can reuse pinned source outputs from the action cache or native tarball
cache. Signed registry responses use retained observations keyed by repository
URL, public-key digest and `metadata_refresh`, which defaults to `initial`.
Offline resolution restores that observation without contacting the origin and
fails on a miss. Change `metadata_refresh` to request a new candidate set;
Struo does not refresh candidates based on elapsed time. Native Hex verifies the
retained signature and repository/package identity before Starlark selects
versions.

Retained response authority is independent of its output destination. Changing
`target_prefix` or the owner does not refresh the candidate set when the URL,
trust key, generation and response policy remain unchanged.

Local caches, object stores with conditional writes, Tuist and Remote Execution
API caches can hold retained metadata. HTTP caches reject metadata acquisition;
pinned Hex source restoration does not require it. Caches differ in what happens
when several machines ask first at the same moment; see
[retained answers](/reference/infrastructure/cache#retained-answers). Struo does
not substitute an uncoordinated local observation for an unsupported provider.
A bad-signature response stays retained for its generation. Correct the origin
or trust configuration and change `metadata_refresh` to request new bytes.

The selected `mix_env` controls which dependencies are present in the root
graph. Each generated package compiles with the environment reported by Mix
for that dependency. `dependency_mix_env` supplies the fallback when Mix does
not report one. This matches native Mix behavior, where a test graph may
contain packages that compile in their own production environment.

Package actions retain the complete native application directory, including
Mix compiler manifests. They also expose bytecode, private resources, and
headers as independently fingerprinted outputs. Consumers of those outputs
therefore do not change cache keys solely because a dependency's compiler
manifest records a different build timestamp.

When dependency compilation reads root application configuration, declare
`config_entry` and include that file plus every transitively imported
configuration file in `config`. Struo reads the root configuration with
`mix_env` and `config_target`, then restores the dependency environment before
running its compiler pipeline. This preserves the distinction between the
root graph environment and each dependency's compilation environment.

Use `target_prefix` when one package declares dependency graphs for more than
one root environment. Separate development, test, and production dependency
targets keep their configuration and action identities independent.

The aggregate target depends on the direct roots of the selected solution. The
synthetic targets carry transitive edges, so Struo still sees and schedules the
complete graph. An optional `roots` list selects application names on the graph
path; the compatibility reader also accepts Hex package names.

## Experimental Prelude-owned Hex Selection

The Mix module exports the pure selection and lock-encoding helpers used by
the graph-acquisition path. Native Mix evaluates executable manifests; the
Starlark helper chooses the dependency set.

`mix_resolve(declarations, metadata, lock = None, lock_text = "",
retained_terms = None, mix_env = "prod", mix_target = "host", sources = None)`
returns one of:

- `{"status": "metadata", "requests": [...]}` with sorted repository/package
  identities whose metadata is missing. It does not publish a partial solution.
- `{"status": "sources", "requests": [...], "metadata_requests": [...]}`
  requests evaluated non-Hex source manifests and any missing registry records.
  Its `source_declarations` map carries the selected effective declaration for
  each requested source, after environment filtering and root overrides.
- `{"status": "conflict", "message": ...}` when the supplied candidates do not
  converge, or `{"status": "limit", "message": ...}` when bounded search is
  exhausted.
- `{"status": "solved", "lock": ..., "lock_text": ..., "dependencies": ...,
  "declarations": ...}`
  with normalized native tuples, proposed native lock bytes and direct edges
  keyed by application name. Returning bytes does not write a source file.

Declarations are maps containing `app`, optional `requirement`, `hex`, `repo`,
`organization`, `optional`, `override`, `only` and `targets`. Root declarations
are filtered for the selected environment and target. Metadata is a map from
`repository/package` to a map of version strings to release records. Each
release contains `dependencies` in the same declaration shape, `managers`,
`checksum` and `outer_checksum`. Callers must authenticate registry metadata
before supplying it. This helper does not make network requests or establish
trust in caller-supplied checksums.

The restricted selector prefers compatible previous pins, otherwise searches
versions in descending semantic order and backtracks on conflicts. Optional
requirements apply only to active package identities; conflicting application
aliases are rejected even through optional edges. Root overrides suppress
lower-level constraints on the same application. Conflicting native `app`,
`env`, `compile`, `manager` or `system_env` options fail convergence unless a
root override selects the effective declaration. Struo forwards the selected
`system_env` into manifest evaluation and compilation as keyed environment.
Native `nil` values remove keys. `MIX_ENV` can differ from the dependency's
selected `Mix.env()`. Overrides of execution-isolation variables such as
`HOME`, tool paths, build destinations and Hex trust settings fail with a
diagnostic. Keyed environment values must not contain credentials.
Non-Hex declarations carry an adapter-owned `_mix_source_key`; `sources` maps that identity to an evaluated
record with `app`, `version`, active `dependencies` and an optional native
`lock` tuple. The helper validates these requirements in the same solution and
omits new path entries from the lock. A raw Git/path declaration without an
adapter identity fails rather than selecting Hex by application name.
This is not complete native dependency-manager parity.

Search is bounded by 10,000 states, a 4,096-state frontier and 4,096 reachable
declarations per state. A selected dependency cycle is rejected. The helper
retains unrelated lock entries and refuses supplied metadata that changes a
compatible pin's recorded checksum.

`mix_version_matches(version, requirement)` implements Mix version ordering
and requirement operators with Hex's prerelease admission policy
(`allow_pre: false`). It accepts `~>`, comparison operators, `and` and `or`.
Build metadata does not affect precedence.

`mix_encode_lock(lock, previous = None, previous_text = "",
retained_terms = None)` encodes a sorted native atom-keyed `mix.lock`. It
supports normalized Hex and Git tuples, preserving the original bytes when
the normalized lock is unchanged. For an unchanged opaque entry, supply its
native Elixir term text in `retained_terms`; otherwise editing an unsupported
entry fails. This term text must come from trusted native lock evaluation,
not from unauthenticated registry data. Encoders do not apply source updates.

## Acquisition Target Kinds

`mix_hex_source` accepts `urls`, `package`, `version`, `checksum` and
`outer_checksum`. It provides `mix_source` after native Hex verification and
nested extraction. The generated package declares this source dependency
separately from its compiled application dependencies.

The resolver emits `mix_repository_metadata` only when fresh declarations
require Hex acquisition or Git source discovery. It observes host repository
policy with Hex before the resolver emits an external acquisition action.
Inactive dependencies, including unused lock entries, do not trigger this query.

`mix_hex_metadata` accepts `package`, `url`, `public_key`, optional
`offline = false` and `refresh_identity = "initial"`. It provides `mix_metadata`
with authenticated candidate versions, checksums and child requirements.
The retained HTTP response is bounded to 16 MiB; a cacheable native Hex decoding
action verifies its signature and origin without selecting versions or making
network requests. With `offline = true`, response acquisition is cache-only.

`mix_source_metadata` accepts `source_root`, `mix_env = "prod"`,
`mix_target = "host"` and a keyed `env` map. It evaluates a private declared
source projection and provides `mix_metadata` containing the application's
version and raw dependency declarations. `source_root` selects the project;
its literal directory tree supplies source files, excluding generated state.
`srcs` records source ownership. Generated targets also carry the owner's
supporting input globs and explicit environment removals. Both evaluations use
`read-only-workspace`, deny network access and remain uncached. Generated root
metadata targets set `_mix_root`, `_mix_manifest` and `_mix_lockfile` to evaluate
the original root lock. `_mix_publication` carries original read and directory
preconditions through deferred resolution. Query and affected-test replay
check these producers through their tracked reads, as described above.
Generated Git metadata targets set `_mix_git_submodules = true` when the native
declaration requests recursive pinned submodule acquisition. Its default is false.
Generated local and Git metadata targets carry `_mix_source_app` and
`_mix_source_manager`, preserving explicit or inherited Rebar manager selection
even when a local dependency has no `mix.exs`. Both declaration evaluations use
that identity and remain uncached.

`mix_resolved_dependencies` aggregates compiled applications and emits proposed
`mix.lock` and `source-update.json` outputs. Its attributes are `lock_text`,
`previous_text`, `lock_exists`, `destination` and optional `path_destinations`.
The proposal records the prior SHA-256 or explicit absence and any semantic
preconditions supplied in resolver-owned `_mix_publication`. A manually declared
target without those preconditions guards only the prior lock and cannot certify
fresh resolution. A build does not apply it. These low-level kinds share the
`mix-acquisition-minimal` starter.

The `mix-dependencies-graph` starter demonstrates the production resolver with a
native path dependency and a consumer that calls it during compilation. It builds
offline without a checked-in graph snapshot. Discover its files through
`struo query example mix_dependencies mix-dependencies-graph`.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_mix_umbrella` | bool | no | `false` | Resolver-owned marker for the dependency set an umbrella root shares with its children, which leaves the children to their own targets |
| `_mix_promised_apps` | list&lt;string&gt; | no | `[]` | Resolver-owned direct root package names referenced by automatically discovered umbrella children; preserved across metadata rounds |
| `_mix_path_only` | bool | no | `false` | Resolver-owned marker allowing an absent lockfile only for an entirely local path dependency graph |
| `_mix_resolve_envs` | list&lt;string&gt; | no | `[]` | Resolver-owned Mix environments of the same project resolved together with `mix_env` in one Mix invocation |
| `manifest` | string | no | `mix.exs` | Package-relative Mix project manifest used to select the active graph |
| `lockfile` | string | no | `mix.lock` | Package-relative authoritative lockfile |
| `metadata_refresh` | string | no | `initial` | Explicit signed-registry observation generation; change it to acquire new candidates |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs supplied to the resolver |
| `graph_file` | string | no |  | Checked-in [JavaScript Object Notation](https://www.json.org/json-en.html) snapshot with exact manifest, lockfile, Mix environment, and resolver input bindings |
| `vendor_dir` | string | no | `deps` | Package-relative directory containing fetched dependency source trees |
| `path_dependencies` | map&lt;string, string&gt; | no | `{}` | Active path dependency application names mapped to first-party Struo targets |
| `mix_env` | string | no | `prod` | Mix environment used to evaluate dependency declarations |
| `dependency_mix_env` | string | no | `prod` | Fallback Mix environment used to compile a dependency when Mix does not report one |
| `config` | list&lt;string&gt; | no | `[]` | Root configuration inputs available while compiling dependencies |
| `config_entry` | string | no | empty | Root configuration entry loaded before dependency compilation; it must match an expanded `config` input |
| `config_target` | string | no | `host` | Root Mix target used while reading `config_entry` |
| `roots` | list&lt;string&gt; | no | `[]` | Optional application or Hex package names exposed as direct roots |
| `target_prefix` | string | no | `mix` | Prefix for generated package target names |
| `_mix_resolved` | bool | resolver-owned | `false` | Marks a graph expanded from the lockfile |
| `_mix_locked_roots` | list&lt;string&gt; | resolver-owned | `[]` | Records generated root target names |

The underscore-prefixed attributes are produced by the resolver and should not
be set in `struo.star`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | Direct locked package roots emitted by the resolver |

Transitive package relationships are ordinary `deps` edges between generated
`mix_package` targets.

## Providers

The target emits `mix_dependency_set` and `elixir_app`. The `elixir_app`
provider aggregates every reachable package so first-party Elixir targets can
consume one dependency edge.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Example

```starlark
mix_dependencies(
    name = "mix_dependencies",
    srcs = ["mix.exs", "mix.lock", "mix-dependencies.json"],
    manifest = "mix.exs",
    lockfile = "mix.lock",
    graph_file = "mix-dependencies.json",
    resolver_inputs = ["mix.exs", "mix.lock", "mix-dependencies.json"],
    vendor_dir = "deps",
    mix_env = "test",
    target_prefix = "mix-test",
    config = ["config/**/*.exs"],
    config_entry = "config/config.exs",
)

elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    deps = ["./mix_dependencies"],
)
```

The snapshot contains the exact `manifest` and `lockfile` text, the selected
`mix_env`, a `struo_inputs` map, the normalized `lock` object, and a
`dependencies` array. `struo_inputs` contains every exact resolver input except
the snapshot itself. Include each path dependency manifest in
`resolver_inputs`. Graph loading rejects any binding that differs from the
target.
Each dependency records `app`, `dependencies`, `destination`, `manager`,
`top_level`, `path_dependency`, and `custom_compile`. Check in this file to keep
ordinary graph queries independent of the Elixir toolchain. Omit it while
refreshing dependencies so Mix evaluates the active graph, then review and
record the normalized result before restoring tool-free queries.

Map every active path dependency to an ordinary first-party target. The mapped
target participates in the imported root and transitive edges instead of being
silently omitted. Struo stages mapped projects at their workspace-relative
source roots, so the path expression in `mix.exs` continues to resolve inside
the isolated build workspace:

```starlark
path_dependencies = {"local_helper": "./local_helper"},
```

## Supported Sources and Build Managers

Locked Hex and Git entries are supported. A generated package may use Mix or
Rebar 3 as its build manager. Make-only packages and dependency declarations
that override the compile command fail explicitly.

The live graph reader requires Erlang 27 or newer for its built-in JavaScript
Object Notation encoder. Checked-in snapshots do not require Mix or Erlang
during graph loading.

## Sources

- [Mix dependencies](https://hexdocs.pm/mix/Mix.Tasks.Deps.html) defines the
  project dependency forms, environment selection, and native graph behavior.
- [Hex usage](https://hex.pm/docs/usage) explains repeatable fetching and why
  the lockfile should be committed.
- [Hex package checksums](https://hex.pm/docs/faq) explains the integrity role
  of package checksums preserved by generated targets.
