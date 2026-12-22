# System dependencies in the build graph

Status: pinned Nixpkgs output import, Linux runtime closures from a binary cache, script and native tool bindings, and remote scheduling of frozen, single-system derivation graphs implemented. Native library linking, automatic substitute selection, and mixed-platform execution remain proposed.

Struo should provision a tool or library only when a selected action needs it.
Use Nixpkgs as the package source and Struo to schedule and cache the selected
dependency closure. A developer building from a committed lock should not need
to install Nix or Mise to obtain those packages. Existing toolchain resolution
stays in place until graph-backed tools can replace it.

[Thorn](https://github.com/anomalyco/thorn) provides a useful precedent. It
uses pinned Debian packages, including compilers and libc, as inputs to a
private `/usr` and reuses cached builds at matching store paths. Struo adopts
the private, pinned-input model without using Thorn code, its cache format, or
a second package backend.

## Attach requirements to the consuming action

Declare package producers once. Select them where they are used, with execution
platform constraints for tools and target platform and ABI constraints for
headers and libraries. A cross-compiled binary may need a native `protoc` and
a target-architecture `libz`; those are separate dependencies. Multiple
consumers can share the same exact producer. In a monorepo, selecting a docs
target should never provision a compiler that only a backend needs.

| Entry point | Where the edge belongs |
| --- | --- |
| Starlark target | Declare dependency roles in the target kind. Read the provider and list its files as inputs of the action that uses them. `system_dependency` already exposes its output this way. |
| Native Cargo | Keep crate resolution in `Cargo.toml` and `Cargo.lock`. In `struo.toml`, use `bind` on `cargo_workspace` to give `protoc` to the `build.rs` of any package in the resolved graph, members and registry crates alike. A sibling crate gets no edge. Connecting target-ABI headers, libraries and flags to final link actions is a separate contract. |
| Native Xcode | Bind the native target and, when needed, a specific build phase from `struo.toml`. The Xcode adapter passes an auxiliary tool to that phase. Xcode, SDKs, and signing identities remain facts about a compatible executor, not cached packages. |
| Annotated script | Let the header bind named tools to workspace targets. Resolve them through the graph before invoking the script, then expose the resolved paths to that script only. Count the tool outputs as inputs of cacheable scripts. Execution-only scripts still restore cached tool producers and always run their own command. Leave `needs` for script prerequisites. |
| Event trigger | Select a target and capability as today. The target owns its dependencies, so an event and a manual invocation use the same closure. |

A Starlark target kind can already declare `dep("generator", ["artifact"])`.
If its manifest binds the role to a pinned package that contains `protoc`, its
action can use the package without changing `PATH`:

```starlark
root = ctx["deps_by_role"]["generator"][0]["artifact_root"]
generated = declare_output("generated")
run_action(
    argv = [root + "/bin/protoc", "--cpp_out=" + generated, "schema.proto"],
    inputs = [root, "schema.proto"],
    create_dirs = [generated],
    outputs = [generated],
)
```

For example, a Cargo workspace binds `proto_codegen`'s build script to
`tools/protoc` with `bind.proto_codegen = { PROTOC_ROOT = "tools/protoc" }`.
An Xcode workspace binds a tool with
`bind.App."Generate API" = { PROTOC_ROOT = "tools/protoc" }`.
Both maps belong in the native seed target's `attrs` in `struo.toml`.
A build-time executable uses the execution platform. Linking `compression_sys`
to `sysroots/zlib` would require a separate target-ABI binding, not an entry
in `PATH`. Tools that load the graph need an explicit provision-before-analysis
edge rather than a dependency on a target that does not exist yet.

### Bindings are data on declared binding points

Each native target kind owns one `bind` attribute whose schema names its binding
point: package build scripts for `cargo_workspace`, shell phases for
`xcode_workspace`. Bindings are literal maps, so `struo.toml` and `struo.star`
declare them the same way and the edit commands can rewrite them. Each kind checks
them against the resolved native graph, after resolution but before lowering a
slice. An unknown name fails with the nearest valid names whichever targets the
command selected.

Three alternatives were rejected:

- A Starlark mapper that edits the resolved graph produces edges no edit
  command can change, and any change to it re-analyzes every target. It also
  runs too late for the compiler, because Cargo resolution already needs
  `rustc`. Mappers and aspects remain an open question for the Starlark graph
  work, and binding points give them a typed place to add edges later.
- Binding automatically from native signals such as Cargo's `links` key would
  pick the right crate, but not make it use the pinned package. Of 23 popular
  `-sys` crates, 14 quietly build a bundled copy when the library is missing,
  and build tools such as `protoc` and `cmake` have no signal at all.
- Metadata in native manifests cannot annotate registry crates, and Xcode
  projects have nowhere to put it.

## Read frozen derivations; preserve their execution contract

An explicit lock refresh evaluates a pinned Nixpkgs revision for the selected
attributes, systems, and output names. Use Nix in a managed evaluator or
dedicated worker for that step; do not implement a second Nix language in
Struo. Record the resolved derivation graph and the pinned sources as data.
Keep that data referenced by `struo.toml`; it does not override workspace
configuration. Normal graph loading must not evaluate moving registry heads
or contact the evaluator.

Today `system_dependency` selects a versioned pin from the Starlark catalog
through `attrs.package` or reads custom `.narinfo` files from `srcs`. It verifies
the hash of the uncompressed archive, which survives recompression by the cache,
and extracts the output into the workspace. An output with references needs the
`.narinfo` of every store path in its runtime closure. Each path is its own
action and cache entry. Isolated Linux actions mount the closure read-only at
its logical `/nix/store` paths; macOS has no equivalent and rejects it.
The Nix cache URL defaults to `https://cache.nixos.org`. A worker can also build
a pinned Nixpkgs output and export it to a mirror using `nix copy`. The ordinary
build uses the built-in or project-supplied pin and stores the extracted
tree in Struo's cache. It does not use the Nix evaluator or daemon.

A general derivation is a separate execution mode. It needs the
exact store paths and selected outputs, build and runtime reference closures,
builder environment, and the right sandbox, permissions and network policy.
Never pass the builder directly to an ordinary command action with a host
`PATH`. Reject unsupported store or derivation semantics before execution.

The source worker realizes one frozen derivation per Struo action, without
network access, substitutes, or implicit builds of predecessors. A
`nix_closure` resolver expands the checked-in derivation graph into those
actions, stopping at already-realized inputs selected when preparing the lock.
Each action restores its input exports into a private store. Intermediate
exports include their runtime references, while the final output must be
relocatable. Only the evaluator and dedicated build worker need Nix.

The initial closure uses a single seed export, so changes to its bytes can
invalidate every action. Splitting this into independently keyed store inputs
could improve reuse across different roots. Mixed-platform builds also need
per-action executor selection so an Xcode action can consume a compatible
artifact built elsewhere.

## Cache declared products, not host installation state

Key a realization on the derivation semantics, verified input bytes or trees,
outputs, platform and compatible executor policy. Nix store paths identify
inputs and references; they are not proof of a tree's content. Store verified
output trees and closure metadata in Struo's CAS. Restore under the same
logical store paths inside a private execution root where needed, never into
the global host store. If using Nix binary substitutes, verify trusted
signatures, content hashes, and references before importing them. A cache hit
must produce the same inputs as a local or remote build.

Estimate a cache restore separately from a build. Admit compilation through
the same resource pool as other graph actions, using generic defaults until
observations can inform estimates. Propagate worker platform constraints
through declared inputs. A cache hit does not make a Linux binary executable
on macOS or a target library linkable against another ABI. Packages that depend
on a service, kernel, privileged install, inaccessible absolute paths, or a
licensed SDK need an executor with those facts. Pin the executor identity where
it affects outputs. Do not cache or replay its host mutations.

## Toolchains needed before discovery

A resolver may need its compiler before it can enumerate project targets.
For a root `cargo_workspace`, `attrs.toolchain` names a root `system_dependency`.
For an explicit target, Struo first resolves projects that can load without
the compiler and follows the target's dependencies. If this reaches the Cargo
seed or an edge that discovery could not resolve, Struo prepares the compiler
and retries discovery. This also covers generated targets whose names do not
identify their resolver. A workspace-wide build prepares the compiler up front.

The built-in Starlark prelude selects the distribution and checks the project's
version pin. A separate producer graph restores its archives through the
workspace cache. The CLI verifies each digest and stages the tree atomically.
The compiler identity includes the archive set. Per-crate library edges stay
in the project graph and do not block unrelated crates.

This first implementation selects one toolchain for the invocation. It mounts
the distribution read-only at its compiled prefix on x86_64 Linux. Workers
must provide the same mount before they can execute these actions, so the CLI
rejects remote execution for this selection. The private mount does not make
the resulting binaries relocatable.
