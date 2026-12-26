# Working on Struo

Conventions for humans and AI agents contributing to this repo.

## GitHub

- Use Conventional Commit style for pull request titles, such as
  `fix(docs): update deployment route`.
- Do not prefix pull request titles with `[codex]`.
- Releases take their version from commit messages, and a breaking marker
  (`!` after the type, such as `refactor!:`, or a `BREAKING CHANGE:`
  footer) ships a new major version. Never add one unless a maintainer
  explicitly asks for a major release in that change. Describe an
  incompatibility in plain prose in the commit body instead.

## Module Layout

**Avoid monolith Rust files.** When a `lib.rs` or `main.rs` grows past
roughly 200 lines or starts mixing unrelated concerns, split it into a
module per responsibility. The top-level file should read as a table of
contents: re-exports, `mod` declarations, and dispatch.

Tests live next to the code they exercise: `#[cfg(test)] mod tests { ... }`
inside each module file. Cross-module integration tests go under
`crates/<crate>/tests/`.

## Manifest Files

Struo has one configuration file: `struo.star` at the workspace root, written
in Starlark, plus in-source script `# struo` headers. It declares the workspace
settings and every target. Do not add a new Struo-owned dotfile, another config
format, or a second layer that overrides the manifest. The one
other Struo-owned path is `struo.lock/`, which `struo lock` generates: one file
per package, holding pins and no settings (RFC 0005). Ecosystem manifests that Struo reads
cooperatively (such as `Cargo.toml` and `Package.swift`) are not Struo
configuration and are unaffected by this rule.

- `directory("path", function)` in the root file declares the targets of a
  subdirectory. The function can live in a `.star` file beside that code, which
  the root file loads. Struo never reads a `struo.star` below the root.
- Loading must not walk the repository. Only `glob()` and the wildcards in
  `workspace(projects = [...])` list directories. Native projects are found at
  the root and in the directories `projects` names.
- The `.struo/` directory at the workspace root is cache and runtime
  state, not a manifest. It is gitignored.
- Scripts declare their execution metadata with `# struo` headers in the
  script file.

## Scope

Struo starts with cacheable and remotely executable scripts plus the
runtime API, and is expanding toward build-system capabilities. Scripts
remain the migration ramp into the Struo build graph. Build graph work
should follow RFCs and keep the agent-facing graph model typed,
queryable, and structurally editable.

Keep the current CLI surface centered on:

- `struo exec` for literal commands and annotated script files
- `struo lock` for pinning the dependencies of every project
- `struo cache` for CAS and action-cache primitives
- `struo runtime` for JSON-RPC runtime sessions
- `struo auth` and `struo toolchain` for supporting infrastructure

New build graph CLI, target kind, and query surfaces should be introduced
deliberately and documented in the relevant RFC or implementation plan.

Generic surfaces must stay ecosystem-neutral. CLI commands, Rust APIs,
MCP tools, and shared graph/query records should not hardcode examples,
field names, or behavior around one toolchain such as Apple, Cargo,
npm, SwiftPM, or crates.io. Put ecosystem-specific behavior behind a
resolver or Starlark target kind implementation, or behind a dedicated
toolchain guide/reference page so future ecosystems can plug into the
same shape instead of requiring parallel CLI or MCP surfaces.

When adding an infrastructure provider, include its docs and sidebar entry in the same change. Follow the provider documentation checklist in `web/AGENTS.md`.

## Graph Modules

Struo exposes a doc-less surface for coding agents: an agent should be
able to discover what target kinds exist, pull a runnable starter, validate a
draft, and commit an edit using MCP tool calls alone, without reading
prose docs. When adding support for a new toolchain (Android, JVM,
Rust, etc.), mirror the shape already established for the Apple target kinds
rather than inventing a parallel surface.

Rust code must stay toolchain-agnostic. Toolchain knowledge (Cargo,
SwiftPM, Xcode, Gradle, Zig, Mix, npm, and the rest) lives in the
Starlark target kinds under `crates/struo-frontend/prelude/`, such as
`rust.star`, `swift_package.star`, `zig.star`, and `elixir.star`. The
graph, analysis, execution, and cache code in `struo-frontend`,
`struo-core`, `struo-cas`, and `struo-cache-core` must not match on a
toolchain name, parse a toolchain's manifests or output, or hardcode its
flags, paths, or defaults. The Rust side provides generic primitives,
typed graph plumbing, validation surfaces, and execution policy that
target kinds compose to express their needs.

When a target kind needs something Starlark cannot express, add a
generic primitive to the Starlark globals in
`crates/struo-frontend/src/analysis/globals/` (actions, file actions,
host probes, codecs), name it for what it does rather than for the
toolchain that asked, and call it from the prelude. For example,
`rust.star` reads `Cargo.toml` through the generic `toml_decode`, and
`xcode.star` caches host probes through `host_cached_command`; neither
primitive knows about Cargo or Xcode. Cover a new primitive with a
prelude test under `crates/struo-frontend/tests/prelude/` and document
it in the Starlark modules reference.

Target kind actions should not shell out to `/bin/sh -c` to do
filesystem or environment setup. A hand-built shell script bakes in
assumptions about the host that do not hold everywhere Struo runs: a
POSIX shell on `PATH`, the flags and semantics of `rm`, `mkdir`, `ln`,
and `cd`, shell quoting rules, and how environment variables expand. It
also hides that work from the action model, so inputs, outputs, and
cleanup stop being visible to caching and scheduling. Prefer the
Rust-exposed action primitives instead: declare inputs and outputs
explicitly, use `clean_paths` and `create_dirs` on `run_action` for
removals and directory creation, `write_path` to materialize files,
`host_file_read` and its siblings for analysis-time reads, and invoke
tools directly with an `argv` list rather than a shell command string.
When a primitive is missing, add it to the Rust side rather than
reaching back for a shell. Use a shell only when a target kind genuinely
needs shell semantics, and resolve the interpreter through the toolchain
rather than hardcoding `/bin/sh`.

Starlark target kind contract changes must update the public Starlark modules
reference in the same change. This includes new globals, changed `ctx`
fields, action declaration semantics, provider expectations, schema
helpers, loading behavior, or project module authoring guidance. Shared
Starlark helpers should live in the common prelude instead of being
copied into each toolchain file. The Starlark prelude index owns the
built-in module source order, so adding or removing a target kind family should
not require Rust executor changes.

Every new toolchain target kind should preserve these invariants:

- The target kind is discoverable through `struo_list_target_kinds` and its full
  contract is fetchable through `struo_query_schema`.
- The target kind ships at least one runnable starter example as a real
  directory owned by the module package (manifest plus sources). The
  exported Starlark target kind symbol declares it through
  `example(slug, name = ..., use_when = ..., path = ...)`; `path`
  defaults to `examples/<slug>`, and inline manifest strings are not
  allowed. Example paths are relative to the module package and must stay
  inside it so target kinds can be published through a registry as a portable
  unit.
- Every example loads under the examples integration test
  (`crates/struo-frontend/tests/examples.rs`) without emitting any
  diagnostics. If the target kind has an `impl`, the example must build.
- User-visible failures surface through the structured `Diagnostic`
  shape (`code`, `target`, `attribute`, `repairs`). Validation lives
  in `target_validator`; the editor in `manifest_editor` reuses the
  same shape so retries are single-shot for the agent.
- Every MCP tool has a matching `struo query` or `struo edit` CLI
  subcommand so a human can reproduce what an agent does from the
  terminal.

The built-in Apple target kinds and their portable starter examples are the
reference implementation. Treat their module-owned examples, schema
metadata, validation, and MCP/CLI discovery shape as the template when
wiring a new toolchain.

## Native Graph Reproductions

`struo query graph-repro` (MCP `struo_export_graph_repro`) exports a
native project with its `manifests` copied (files listed in
`export_filtered_manifests` reduced by its `export_manifest` filter, such
as Swift sources to their imports) and every other file empty,
plus `repro.json` with the loaded graph or loading error, a drafted
`ISSUE.md`, and `graph-repro.tar.gz` to attach to it. When a user
reports a native graph that fails to load or disagrees with the native
build system, ask them for this export instead of their sources. To fix
one, load the export's `workspace/` to reproduce the gap, reduce it to a
fixture under `fixtures/native_graphs/` or a prelude test in
`crates/struo-frontend/tests/prelude/native_graphs.rs`, confirm the test
fails, then fix the target kind. When a resolver needs a file's contents
to derive the graph, add its glob to that `native_project`'s `manifests`
so later exports carry it.

## Target Names And Paths

Do not invent a path-like target grammar. When a target can be
identified by a native package name (a Cargo crate, a SwiftPM product,
an Xcode scheme, an npm workspace) or by a filesystem path relative to
the workspace, use that. Reserve any Struo-specific selector for cases
where native naming genuinely cannot express the intent, and mirror
filesystem path semantics rather than a parallel notation.

Where a name must be typed, auto-discover where possible. When
discovery fails, the error message must include the exact corrected
syntax and a shortlist of nearby valid targets. A "target not found"
error that only echoes what the user typed is a bug.

## Resource Budgeting

Struo's design requires that resources be bounded and budgeted. Every
command that admits concurrent work operates within an explicit memory
budget, defaulted to two thirds of the memory visible to the host or
container and overridable with `--memory-limit`. The
`ResourceLimits`/`ResourcePool` types in `struo-core` own this budget.
Each local action reserves its declared memory estimate (defaulting to
250 mebibytes when undeclared) before it starts; the scheduler admits
more work only when the combined reservations fit within the budget.

New code that executes actions, captures command output, or restores
cached artifacts must respect this boundary. Stream large files through
bounded buffers and temporary files instead of buffering whole artifacts
in memory. Do not introduce parallel work that bypasses the resource
pool's admission control. Generic Rust code must not hardcode memory
limits, action estimates, or concurrency ceilings for specific
toolchains; those values belong in target kind resource declarations or
the resource limits configuration.

## SDK API And Docs

Struo ships SDKs for Rust, C, JavaScript (Node.js and the browser), Ruby, Swift,
and Elixir. All of them are public API. They cover cache access, single
commands, and graph builds; add another capability only on an explicit product
decision. Do not expose script execution, runtime sessions, frontend parsing,
or provider internals through an SDK by accident.

**The SDKs must stay consistent with each other, in what they can do and in how
their APIs are designed.** People use Struo from several languages at once, so
what they learn in one SDK has to hold in the next.

- Capabilities: implement shared behavior once in the `struo` crate, and add a
  new capability to every SDK in the same change. When a platform cannot support
  one, such as graph builds in a browser, say so and why in that SDK's guide.
- API design: before naming anything, read how the other SDKs name it. Concepts,
  options, defaults, progress events, result fields, and error kinds match
  across languages. Only spelling, error handling, and concurrency follow each
  language's conventions, such as `async` in Swift and messages in Elixir.
- Docs: update every affected guide in `web/priv/docs/guide/sdk/` in the same
  change. The guides share one section order and equivalent examples, and
  behavior common to all SDKs is explained once, in the SDK reference. The
  overview stays a short introduction that links to the guides.

Treat method names, return types, default cache behavior, memory ownership, and
async behavior as compatibility-sensitive. Avoid regressions in the public API
and call out deliberate breaking changes in the pull request description. When
consistency would break a released API, add the consistent form beside it.

## Tests

- Rust unit tests cover in-process behavior such as digest stability,
  parser errors, cache key partitioning, and runtime query logic.
- Shellspec (`spec/*.sh`) covers the CLI's external contract end to
  end. Run `mise exec -- shellspec` after a release build.

## Internal Logging

Every `struo` CLI invocation creates a UUIDv7 session log under the
platform log directory. On Linux this follows XDG state directory
conventions; on macOS logs land under `~/Library/Logs/Struo` so they are
visible from Console.app.

Use `tracing` for internal execution logs instead of printing debug
information to stdout or stderr. Log enough structured context to
reconstruct execution: command surface, target ids, action digests,
cache hit or miss decisions, remote provider choices, retry attempts,
durations, and failure causes. Do not log secrets, auth tokens, full
environment dumps, or command arguments that may contain credentials.
Prefer fields over string interpolation so logs stay queryable.

## Toolchain

The mise Rust pin, workspace `rust-version`, and web builder's Rust image
version must match. Update them together with the source-build compatibility
docs when deliberately raising the MSRV. CI checks the three pins and passes
the workspace version to Windows build and CAS test jobs. The Windows
release graph job uses mise.

## Native Dependencies

Linux builds need `libcap-ng-dev` because the embedded Microsandbox
provider links through native KVM support, and `libasound2-dev` because
the CLI links the ALSA backend of its audio output layer. The ALSA
library is a load-time dependency of the resulting binary even when
sound is never used, so `libasound2` has to be present on Linux hosts
that run it. Install both before running workspace builds locally on
Linux:

```sh
sudo apt-get update && sudo apt-get install -y libcap-ng-dev libasound2-dev
```

Every Linux job that compiles the workspace needs the same two packages,
release jobs included.

## Android Toolchain

Run the Android setup task before building or testing Android target kinds
locally:

```sh
mise install
mise run android:install-sdk
```

The task accepts Android SDK licenses, installs the SDK packages used by the
bundled Android examples, and creates `~/.android/debug.keystore` when it is
missing. Run it after a fresh checkout or after changing Android SDK versions
in `mise.toml`.

## Style

- No em dashes in user-facing text: README, docs, PRs, commits, and
  release notes. Rewrite with a comma, semicolon, or sentence break.
- No roadmap-phase numbers in code or doc comments. Describe behavior,
  not milestones, since milestones rename and the comments rot.
- No source code paths in user-facing docs. The website and release
  notes describe what Struo does and how to use it, never where the
  code lives. Source paths rot under refactors, mean nothing to a
  reader who isn't editing the repo, and leak implementation detail
  through the public surface. Describe behavior, link to the
  reference, or quote `struo.star` shapes instead.
- Default to writing no comments. Add one only when the why is
  non-obvious.

## Concurrency

Parallelize as much as possible. When work units are independent (graph
target builds, action executions, network fetches, file reads, test
runs) drive them concurrently with tasks, joins, or `try_join` rather
than serialising them. Sequential code should be a deliberate choice
for data dependencies or ordering constraints, not the default.

## Running Things

Use `mise run graph --` for Struo's own builds and declared Rust tests. It
prepares the graph and runs the checkout's bootstrap CLI with the shared cache.
Amp orbs prepare it during setup. The driver follows the checked-out commit.
To exercise uncommitted CLI or prelude changes, build `crates/struo-cli/struo`
and run `.struo/out/crates/struo-cli/struo/struo`.

```sh
mise run graph -- build crates/struo-cli/struo
mise run graph -- test crates/struo-engine/struo_engine_unit_tests
mise run graph -- test --changed-path crates/struo-engine/src/analysis.rs
mise run graph -- test --all
```

`--all` covers the tests declared in `struo.star`, not every Cargo integration
test. On Linux the frontend examples require Landlock ABI 1. If the orb lacks
it, report those failures and leave read-only confinement enabled. For website
targets pass `--config website=true`.

Use Cargo for missing targets, individual test filters, workspace checks and
Clippy. Use the release build for ShellSpec.

```sh
mise exec -- cargo test -p struo-cli --test cargo_workspace
mise exec -- cargo check --workspace
mise exec -- cargo clippy --workspace --all-targets -- -D warnings
mise exec -- cargo fmt --all -- --check
mise exec -- cargo build --release
mise exec -- shellspec
```

`mise exec --` is required because the project's toolchain is mise-managed;
calling `cargo` directly will miss the pinned rustc.

Run optimized tests with `mise run test:release` rather than
`cargo test --release`. The release profile's ThinLTO makes every test binary
link with 1.5 to 2.5 GiB, which runs a 16-core orb out of memory at Cargo's
default parallelism. The task builds with the `release-test` profile, which
drops LTO, and caps Cargo's jobs to the memory available. It takes the same
arguments as `cargo test`, and defaults to `--workspace`.

## Action presentation

`crates/struo-presentation/` owns the bounded, ecosystem-neutral package/platform/context contract; see its AGENTS.md. Emit only selected, resolved metadata in Starlark kinds, not guesses from labels or worker placement. Preserve presentation in deferred expansions and reusable action outcomes without adding it to action identity or execution fingerprints. Declare resolver-emitted presentation-only attributes in their target-kind schemas and validate generated starter graphs, not only action-lowering tests.

## Logical action history

`ActionCompleted.history` is opt-in producer-owned cross-run identity, separate from execution/cache identity and presentation. Use versioned namespaces and bounded canonical components; do not derive equivalence from display labels, indices or cache digests. `run_action(history = action_history_key(...))` stores keys in legacy-defaulted actions/outcomes and replays cached keys; deferred children never inherit them. Select native structural output variants, not toolchain/configuration fingerprints. Cargo keys distinguish resolver logical labels even within one package, sources, compatible ranges, target names, phases and host twins, normalize crates.io index protocols, and omit ambiguous/private origins. Keep schema/public docs, bridge/transport, digest-invariance and cached-replay regressions current. Server collision suppression must never fail event projection. First observation is limited to retained reported data.

## Live action reporting

Subscribe before publishing the first run event and drain queued completions before shutting down the reporter. Authentication applies to every event service call. Target summaries must not stand in for declared actions: persist per-action identity with reusable target outcomes and replay each as a cache hit. Cover transport delivery in `struo-events-client/tests/end_to_end.rs` and retained action identity in the graph target-outcome tests. Source-file statuses are presentation only: classify against the exact reported commit once per run, reclassify cached action paths at event ingestion, and trim paths and their packed statuses together. Failed or incomplete Git tree collection must report UNKNOWN for every path, never legacy empty statuses. A streaming run that receives SIGINT or SIGTERM completes as cancelled with the signal name as its reason, drains for at most a few seconds, and then exits by that signal; a second signal exits at once (the same signal repeated within a quarter of a second counts as the same request), and runs that never connected keep the default signal behavior. A test schedule forwards the first signal to its batch processes, which stream their own runs, and waits for them before exiting. Cover signal handling with the spawned-process tests in `struo-cli/tests/cancelled_run.rs`.
