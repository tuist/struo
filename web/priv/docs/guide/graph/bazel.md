# Bazel Workspaces

Build supported actions from a `MODULE.bazel` workspace through Struo's
experimental graph-owned dependency resolution. Struo selects modules, acquires
repository inputs as graph actions, and asks a pinned Bazel analysis bridge for
the requested action closure. It does not use native Bazel dependency solving
or snapshot repositories from an existing Bazel output base.

This is a development integration, not a drop-in replacement for ordinary
Bazel or Bazelisk builds. Graph-owned test, run, and coverage execution remain
unsupported. WORKSPACE-only projects fail before native discovery or resolution.

To write a Struo build in Starlark instead of reading Bazel files, see
[Starlark Build Files](/guide/graph/starlark). [Bazel Parity](/guide/graph/bazel-parity)
compares both approaches with Bazel on one workspace.

## Prerequisites

The build path requires:

- A `MODULE.bazel` workspace with supported dependency declarations. Include
  an existing `MODULE.bazel.lock` and local modules' declarations in the
  resolver inputs.
- The pinned Bazel **9.3.3** installation, a compiled selected-graph analysis
  bridge, its Python driver, and a real Python interpreter. Installing Bazel
  or Bazelisk alone does not provide this bridge. Authenticated release
  packaging remains unfinished.
- An executor with OS-enforced read-only-workspace confinement and denied
  network access for native evaluation. Executors without that confinement
  reject evaluation. On macOS, use a real Python interpreter rather than the
  `/usr/bin/python3` Xcode launcher stub.
- The host tools needed by the selected build actions.

Configure `native_tool` on the workspace seed with `install_base`, `bridge`,
`driver`, and `python`. These environment variables fill missing entries:

| Variable | Value |
| --- | --- |
| `STRUO_BAZEL_INSTALL_BASE` | Pinned Bazel 9.3.3 installation directory |
| `STRUO_BAZEL_BRIDGE_CLASSPATH` | Compiled analysis bridge classpath |
| `STRUO_BAZEL_DRIVER` | Analysis driver file |
| `STRUO_BAZEL_PYTHON` | Real Python interpreter executable |

Automatic discovery also requires a discoverable `bazel` executable. That
executable does not replace the pinned analysis tools or authorize native solving.
With these prerequisites configured, Struo recognizes `MODULE.bazel` without
writing a manifest. Recognition of `WORKSPACE` and `WORKSPACE.bazel` produces a
migration diagnostic, not usable WORKSPACE integration.

Struo reads supported unconditional `common`, `build`, and `test` options from
the Bazel workspace's `.bazelrc`, even when omitted from resolver inputs. It
rejects imports, named configurations, startup options, and unknown flags rather
than ignoring them. See the [Bazel workspace reference](/docs/reference/prelude/bazel_workspace)
for the supported options and command scopes.
The explicit `native_flags` are `--host_platform`, `--platforms`, `--cpu`,
`--compilation_mode`, `--repo_env`, and `--action_env`, each with `=value`.
Output protocol flags belong to the controller and are rejected.

## Start from an existing MODULE project

An explicit [`bazel_workspace`](/reference/prelude/bazel_workspace) seed lets
you declare the resolver inputs and configuration in `struo.toml`:

```toml
[[target]]
name = "bazel"
kind = "bazel_workspace"

[target.attrs]
resolver_inputs = ["MODULE.bazel", "MODULE.bazel.lock", "**/MODULE.bazel"]
native_flags = ["--compilation_mode=fastbuild"]
```

Supply the analysis tools through the environment variables above or a
`[target.attrs.native_tool]` table. Omit the lockfile input only when the
workspace has no lockfile. Local overrides must stay inside the workspace
package; include their `MODULE.bazel` files in `resolver_inputs`.

Inspect the seed and build a requested rule using its generated Struo name:

```sh
struo query targets
struo build bz_src_kura
```

The selector for `//src:kura` is `bz_src_kura`. Fresh `bz_` selectors can
demand deferred rule discovery without building unrelated rules. Querying the
initial graph does not imply that all deferred rules have already loaded.
Use `struo build bazel` to build the workspace seed. Build support depends on
the requested action closure; unsupported required actions fail explicitly.

## Dependency acquisition and lockfiles

The production route supports package-contained `local_path_override` sources,
registry archives, direct `use_repo_rule` declarations, and regular module
extensions. Repository producers run on demand. A consumer can compile once
its required repositories are ready while unrelated source downloads continue.
Native repository and extension evaluation runs uncached, confined, and without
network access; graph download actions supply checksum-verified archive,
patch, overlay, and module inputs.

Builds read the supplied native lockfile but never publish a source lockfile
update. Extension evaluation retains the original lock context and dictionary
order without publishing extension lock changes. The separate experimental
`bazel_module_resolution` target produces a candidate lock and guarded source
transaction for explicit application with `struo edit sources`. It is a
metadata-only workflow, not a substitute for workspace builds or complete
native extension lock writeback. See the [module reference](/reference/modules/).

## Compatibility wrapper

The compatibility command has two distinct routes. A build or test with one
fully qualified label and no extra flags first loads the Struo graph. If it
finds one matching target advertising that capability, it invokes that target.
A graph loading or execution error does not trigger native fallback. In
particular, a matched graph-owned test request fails as unsupported.

Other argument shapes, such as wildcards, multiple labels, extra flags,
queries, and `run`, pass through to the system Bazel executable. A missing or
nonmatching capability also passes through after graph loading succeeds.
The wrapper does not expand deferred targets to find a match, so a fresh
MODULE graph can take that passthrough route even for a single build label.
Those commands use native Bazel dependency resolution and caches outside
Struo's graph. Do not use the wrapper as a guarantee of graph-owned execution.

To opt into this mixed routing, add a mise wrapper, run `mise reshim`, and
activate mise in the shell that starts the build:

```toml
[wrappers.bazel]
command = "struo"
args = ["bazel", "--"]
```

An explicit label is eligible for graph routing only if its target is already
present in the loaded graph:

```sh
bazel build //src:kura
```

For comparison, these direct compatibility calls pass through to native Bazel:

```sh
struo bazel -- --version
struo bazel -- query "kind(rule, //:*)"
```

`STRUO_BAZEL_PATH` selects the passthrough executable. Otherwise Struo searches
`PATH` and honors Bazelisk shims. This setting does not configure `native_tool`.

## Limits and caching

- `query` and `exclude_packages` control rule enumeration. `test_query`
  selects test roots but does not enable graph-owned test execution.
- Complete `toolchain_inputs` must cover implicit host tools, system headers,
  compiler subprocesses, and link libraries before spawn caching is enabled.
  Without that declaration, spawns run uncached. Native analysis and repository
  evaluation remain uncached even with it.
- Graph-owned test, run, and coverage execution, registry Git/local-path source
  types, and complete native action compatibility remain unsupported. Enabling
  `coverage_per_test` does not bypass this restriction.
- The authentic embedded tools module's full extension closure is not certified.
  Yanked-version decisions and complete extension lock publication remain open.
- Affected selection remains conservative because native analysis can read the
  staged workspace. The integration does not certify portable graph replay,
  hermetic remote execution, or cross-host cache portability.
- Resolver-generated Bazel targets cannot be authored by hand in `struo.toml`.

## Target kinds and troubleshooting

- [`bazel_workspace`](/reference/prelude/bazel_workspace): MODULE workspace seed,
  analysis configuration, and resolver inputs.
- [`bazel_target`](/reference/prelude/bazel_target): generated library-style rules.
- [`bazel_binary`](/reference/prelude/bazel_binary): generated binary rules;
  graph-owned run remains unsupported.
- [`bazel_test`](/reference/prelude/bazel_test): generated test rules;
  graph-owned test and coverage remain unsupported.

When graph loading fails or disagrees with Bazel, export a
[graph reproduction](/guide/graph/ecosystems) rather than relying on a native
query to reproduce the selected-graph analysis environment.
