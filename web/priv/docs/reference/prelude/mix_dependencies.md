# `mix_dependencies`

A `mix_dependencies` target reads the dependencies of a Mix project from `mix.exs` and
`mix.lock` and makes each package a target of its own, so packages download, compile, and cache
separately. Declare one when you write Elixir targets yourself. In a plain Mix project you don't
need it: [`mix_workspace`](/reference/prelude/mix_workspace) finds the project and creates these
targets. Resolving packages this way is experimental.

## Example

```starlark
mix_dependencies(
    name = "deps",
    srcs = ["mix.exs", "mix.lock", "dependency/mix.exs"],
    resolver_inputs = ["mix.exs", "mix.lock", "dependency/mix.exs"],
)

elixir_library(
    name = "greeting",
    srcs = ["lib/**/*.ex"],
    deps = ["./deps"],
    app_name = "graph_greeting",
)
```

Here `mix.exs` has one dependency, a local project in `dependency/`.

Print the complete starter, with its source files:

```sh
struo query example mix_dependencies mix-dependencies-graph
```

`elixir-library-with-mix-dependency` is a second starter, which reads a
[checked-in snapshot](#read-a-checked-in-snapshot).

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `mix.exs` | Package-relative Mix project manifest used to select the active graph |
| `lockfile` | string | no | `mix.lock` | Package-relative authoritative lockfile |
| `metadata_refresh` | string | no | `initial` | Change it to look for new versions in the registry |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Package-relative text globs supplied to the resolver |
| `graph_file` | string | no |  | Checked-in [JSON snapshot](#read-a-checked-in-snapshot) of the dependency graph, read instead of running Mix |
| `vendor_dir` | string | no | `deps` | Package-relative directory containing fetched dependency source trees |
| `path_dependencies` | map&lt;string, string&gt; | no | `{}` | Active path dependency application names mapped to first-party Struo targets |
| `mix_env` | string | no | `prod` | Mix environment used to evaluate dependency declarations |
| `dependency_mix_env` | string | no | `prod` | Fallback Mix environment used to compile a dependency when Mix does not report one |
| `config` | list&lt;string&gt; | no | `[]` | Root configuration inputs available while compiling dependencies |
| `config_entry` | string | no | empty | Root configuration entry loaded before dependency compilation; it must match an expanded `config` input |
| `config_target` | string | no | `host` | Root Mix target used while reading `config_entry` |
| `roots` | list&lt;string&gt; | no | `[]` | Optional application or Hex package names exposed as direct roots |
| `target_prefix` | string | no | `mix` | Prefix for generated package target names |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `elixir_app` | The packages the project depends on directly. Struo fills this in |

Dependencies between packages are `deps` edges between the generated
[`mix_package`](/reference/prelude/mix_package) targets.

## Providers and verbs

The target emits `elixir_app` and `mix_dependency_set`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The `elixir_app` provider covers every reachable package, so an Elixir target needs only one
edge to this target.

## How packages are resolved

Mix evaluates `mix.exs`, and Struo chooses the versions. Pins in `mix.lock` that still fit keep
their versions and checksums. For a missing or unsuitable pin, Struo fetches signed metadata
from the registry and selects a version. A missing lockfile is fine for public Hex packages.

Each package then downloads and compiles on its own. Its compile target waits only for its own
source and its direct dependencies, so an unrelated download never delays it. Mix and Rebar
compile private copies of the sources with Hex offline. Builds do not fill the project's `deps/`
directory.

An optional `roots` list limits which application names the target exposes. With a checked-in
snapshot it also accepts Hex package names.

### Hex packages

Struo checks the downloaded archive's SHA-256, its inner checksum, and its package name and
version before unpacking it. A legacy pin without an outer checksum makes Struo fetch signed
registry metadata first. It keeps the pinned version when that still fits, and verifies the
inner checksum and the declared dependencies.

You need an installed Hex archive. Struo follows Hex's own mirror, cache, and offline settings,
requires registry signature and origin checks, and keeps credentials out of target attributes.

### Path dependencies

Struo reads the whole directory of a path dependency plus the inputs you declare, leaving out
generated files. Characters such as `*` and `[` in a path are taken literally. Paths are
normalized before Struo checks that they stay in the workspace, as Mix does, without following
symbolic links.

Map an active path dependency to a target of your own with `path_dependencies`. That target then
takes part in the graph like any package. Struo places it at its path in the workspace, so the
path in `mix.exs` keeps working:

```starlark
path_dependencies = {"local_helper": "./local_helper"},
```

### Git dependencies

Struo keeps a pinned URL, commit, and checkout options that still fit. For a missing pin it
looks up the branch, tag, or `HEAD` once and keeps the answer. A full commit ID needs no lookup,
and an annotated tag selects the commit it points at. Full commit IDs are normalized in the lock
revision without changing the checkout options in `mix.exs`.

The package compiles with the complete repository, also when it lives in a subdirectory, so its
manifest and Rebar scripts can read sibling files. Dependencies with `submodules: true` also
fetch nested repositories at their committed revisions, and the lock entry keeps the trailing
`submodules: true`.

### Build managers

A package can build with Mix or Rebar 3. Rebar projects may have a `rebar.config.script` without
a `rebar.config`, as Mix allows.

## Declare what mix.exs reads

List `mix.exs`, `mix.lock`, every path dependency's manifest, and the files those manifests read
in `resolver_inputs`. Without that attribute Struo uses `srcs`.

Struo also runs the real `mix.exs`, uncached, and compares the result with the one it got from
the declared files: dependencies, compiler paths, options, and compiler selection. A difference
fails with a `resolver_inputs` repair, so an undeclared file cannot lead to a wrong dependency
set. The comparison does not prove that a manifest reads only declared files.

These runs get read-only access to the project, no network, and private scratch space. On Linux
they need Landlock. Struo fails on a host that cannot restrict them.

## Queries after a build

On Linux, Struo records every path that the metadata commands read, looked for, listed, or ran.
Once a graph is resolved, queries and affected-test selection reuse it without running Mix
again. When one of those paths changes, the query asks for a build first. Builds that each
resolve one environment, such as development and then production, add to the same stored graph,
which queries can use once every environment is resolved.

The stored answers also depend on the Elixir and Erlang installations, the inherited environment
and, for the Hex repository, the Mix archives and Hex configuration. Struo runs the commands on
every load when

- the host is not Linux;
- `ERL_LIBS`, `ERL_FLAGS`, `ELIXIR_ERL_OPTIONS`, or a similar variable points outside the
  installation;
- the lockfile contains a Rebar package.

## Update mix.lock

A build writes a proposed `mix.lock` and a `source-update.json` beside it, and never changes
your file. Check the proposal first, then apply it without `--check`:

```sh
struo edit sources --check --file .struo/out/mix-resolved/source-update.json --outputs .struo/out/mix-resolved
```

The `mix` in `mix-resolved` is the `target_prefix`.

Before it applies anything, Struo checks that these are as they were when the proposal was made:

- the manifest, the configuration, the declared inputs, and the selected path dependency
  sources;
- files that were absent, and the contents of directories, including a file in the place of a
  directory that could be selected;
- the permission bits of files and directories.

It does not check ownership, access control lists, or other host metadata.

## Registry metadata and offline builds

Struo keeps each signed registry response and reuses it instead of asking again as time passes.
To look for new versions, change `metadata_refresh`, which starts as `initial`. Responses are
kept per repository URL and public key. Changing `target_prefix` or the target's name does not
refresh them. A response with a bad signature is kept too: fix the origin or the trust
configuration, then change `metadata_refresh`.

An offline build uses the kept responses and the package sources from the action cache or Hex's
own cache. It fails when one is missing.

Local caches, object stores with conditional writes, Tuist, and Remote Execution API caches can
hold the responses. HTTP caches cannot, though they can still restore pinned package sources.
Caches differ in what happens when several machines ask first at the same moment; see
[retained answers](/reference/infrastructure/cache#retained-answers).

## Environments and configuration

`mix_env` decides which dependencies are in the graph. Each package compiles in the environment
that Mix reports for it, or in `dependency_mix_env` when Mix reports none. A test graph can
therefore contain packages that compile for production, as in Mix.

To declare dependencies for several environments in one package, give each target its own
`target_prefix`.

When a dependency reads the project's configuration while it compiles, set `config_entry` and
list that file and every file it imports in `config`. Struo reads it with `mix_env` and
`config_target`, then switches to the dependency's own environment to compile.

Consumers depend on a package's bytecode, private files, and headers separately. They are not
rebuilt only because a compiler manifest in the package records a different build time.

## Read a checked-in snapshot

With `graph_file`, Struo loads the dependency graph from a JSON file in your repository and runs
neither Mix nor Erlang while it loads. This path reads package sources from `vendor_dir`,
normally `deps`, so fetch them with Mix first.

```starlark
mix_dependencies(
    name = "mix_dependencies",
    srcs = ["mix.exs", "mix.lock", "mix-dependencies.json"],
    graph_file = "mix-dependencies.json",
    resolver_inputs = ["mix.exs", "mix.lock", "mix-dependencies.json"],
    vendor_dir = "deps",
    mix_env = "test",
    target_prefix = "mix-test",
    config = ["config/**/*.exs"],
    config_entry = "config/config.exs",
)
```

The snapshot contains the exact `manifest` and `lockfile` text, the selected `mix_env`, a
`struo_inputs` map with the exact text of every other resolver input, the normalized `lock`
object, and a `dependencies` array. Each dependency records `app`, `dependencies`,
`destination`, `manager`, `top_level`, `path_dependency`, and `custom_compile`. Loading fails
when any of it differs from the target.

To refresh the snapshot, remove `graph_file` so that Mix evaluates the project, which needs
Erlang 27 or newer. Review the result, record it, and set `graph_file` again.

## What fails

These stop with an error instead of building something different:

- custom registries, mirrors that need credentials, and Git transports that need credentials;
- sparse checkouts, Rebar source overrides, and requirements written as regular expressions;
- packages that only build with Make, and dependencies that override the compile command;
- symbolic links, literal backslashes in Unix paths, projects that depend on empty directories
  or on their own location, and project values that cannot be serialized;
- manifests that depend on undeclared files, the time, or other outside state.

## Resolution functions

These experimental functions are what Struo uses to select versions and write the lockfile. You
can call them from your own Starlark modules. They make no network requests.

### mix_resolve

`mix_resolve(declarations, metadata, lock = None, lock_text = "", retained_terms = None, mix_env = "prod", mix_target = "host", sources = None)`
returns one of:

- `{"status": "metadata", "requests": [...]}` when registry records are missing. `requests` lists
  them as sorted repository/package names.
- `{"status": "sources", "requests": [...], "metadata_requests": [...]}` when it needs the
  evaluated manifests of packages that do not come from Hex. `metadata_requests` lists missing
  registry records, and `source_declarations` maps each requested source to the declaration that
  applies to it.
- `{"status": "conflict", "message": ...}` when no set of versions fits, or when a
  rule below rejects the packages.
- `{"status": "limit", "message": ...}` when the search stops before it finds one.
- `{"status": "solved", "lock": ..., "lock_text": ..., "dependencies": ..., "declarations": ...}`
  with normalized lock entries, the proposed text of `mix.lock`, and direct dependencies by
  application name. It writes no file.

Declarations are maps containing `app`, optional `requirement`, `hex`, `repo`, `organization`,
`optional`, `override`, `only` and `targets`. Root declarations are filtered for the selected
environment and target. Metadata is a map from `repository/package` to a map of version strings
to release records. Each release contains `dependencies` in the same declaration shape,
`managers`, `checksum` and `outer_checksum`. Authenticate registry metadata before you pass it.
The function trusts the checksums it receives.

The function prefers pins that still fit. Otherwise it tries versions from newest to oldest and
backtracks on conflicts.

- An optional requirement applies only when something else needs the package.
- Two packages with the same application name are rejected, also through optional dependencies.
- An override in the root project replaces lower-level requirements on the same application.
- Conflicting `app`, `env`, `compile`, `manager`, or `system_env` options fail unless a root
  override decides.
- A dependency cycle is rejected.
- Unrelated lock entries stay. Metadata that changes the recorded checksum of a pin that still
  fits is refused.

Struo passes the selected `system_env` to manifest evaluation and compilation as part of the
cache key, so do not put credentials in it. `nil` removes a variable. `MIX_ENV` can differ from
the dependency's selected `Mix.env()`. Overriding `HOME`, tool paths, build destinations, or Hex
trust settings fails.

A Git or path declaration carries an identity in `_mix_source_key`. `sources` maps that identity
to a record with `app`, `version`, active `dependencies`, and an optional `lock` tuple. New path
entries are left out of the lock. A Git or path declaration without an identity fails.

The search stops after 10,000 states, 4,096 states waiting at once, or 4,096 reachable
declarations per state. It does not cover everything Mix's own resolver does.

### mix_version_matches

`mix_version_matches(version, requirement)` compares versions as Mix does, with Hex's rule for
prereleases (`allow_pre: false`). It accepts `~>`, comparison operators, `and`, and `or`. Build
metadata does not affect the order.

### mix_encode_lock

`mix_encode_lock(lock, previous = None, previous_text = "", retained_terms = None)` writes a
sorted `mix.lock`. It supports normalized Hex and Git entries and returns the original text when
nothing changed. To keep an entry it does not understand, pass that entry's Elixir text in
`retained_terms`; otherwise editing it fails. Take that text from a lockfile you trust, never
from unauthenticated registry data.

## Sources

- [Mix dependencies](https://hexdocs.pm/mix/Mix.Tasks.Deps.html) defines the project dependency
  forms, environment selection, and native graph behavior.
- [Hex usage](https://hex.pm/docs/usage) explains repeatable fetching and why the lockfile
  should be committed.
- [Hex package checksums](https://hex.pm/docs/faq) explains the integrity role of package
  checksums preserved by generated targets.
