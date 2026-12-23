# `struo.toml` Manifest

Struo uses `struo.toml` files for workspace configuration and build
targets. The file at the workspace root owns settings shared by the whole
repository. Additional manifests declare targets for the package directory
that contains them.

Script execution metadata does not belong in a manifest. Annotated scripts
keep their contract in `# struo` headers described by
[Scripted Automation](/guide/scripted/).

## Discovery

A package can declare the same content in Starlark as `struo.star` instead,
including the root. See [Starlark](/guide/graph/starlark). A
directory with both files fails to load.

By default, Struo discovers every `struo.toml` below the workspace root while
skipping hidden directories. The root manifest can limit that scan:

```toml
[workspace]
include = ["apps/*/struo.toml", "apps/*/struo.star", "packages/*/struo.toml"]
exclude = ["packages/experimental/struo.toml"]
```

`include` and `exclude` contain workspace-relative glob patterns. They match
`struo.toml` and `struo.star` manifests and native project markers such as
`Cargo.toml` and `mix.exs`. A pattern that ends in `struo.toml` does not match a
`struo.star`, so list both when packages use both. An excluded path is always
omitted. When `include` is empty, every discovered manifest and native project
is included unless `exclude` removes it.

Keep [loops](/guide/loops) in `workflows/struo.star`, or in the root manifest.
Struo loads the manifest directly in `workflows/` even when `include` does not
name it. To leave it out, add `workflows` to `exclude`.

A directory exclusion also excludes its descendants: `exclude = ["Demos"]`
prunes the entire `Demos` subtree, without excluding a sibling named
`DemosOther`.

## Root-only Tables

These tables are read only from the root manifest:

| Table | Purpose |
| --- | --- |
| `[workspace]` | Limits manifest discovery with `include` and `exclude`. |
| `[workspace.configuration]` | Selects the target operating system, architecture, and additional configuration tokens. |
| `[flags.<name>]` | Declares a typed flag that `--config <name>=<value>` sets and that adds the token `<name>=<value>`. See below. |
| `[config_settings.<name>]` | Names a set of tokens that must all be active; the name becomes a token when they are. See below. |
| `[platforms.<name>]` | Names an operating system, architecture, flag values, and tokens that `--config platform=<name>` applies. See below. |
| `[reporting]` | Controls whether workspace names may appear in live run argument telemetry. |
| `[modules]` | Loads project target-kind modules from `paths`. |
| `[infrastructures.<name>]` | Declares a named infrastructure provider. |
| `[infrastructure.cache]` | Chooses the shared cache provider. |
| `[infrastructure.execution]` | Chooses the remote execution provider. |
| `[infrastructure.artifacts]` | Chooses the artifact publication provider. |
| `[local_cache]` | Caps the local cache on this machine with `max_size`. See below. |
| `[local_execution_state]` | Opts into managed workspace-local compiler state with an explicit disk budget. |
| `[toolchains.<name>]` | Selects one installation of a toolchain family and names its committed facts file. See below. |
| `[secret_providers.<name>]` | Names the secrets manager a `secret_from_provider` source reads from. See below. |
| `[secret_fingerprints]` | Names the variable holding the key that makes secret fingerprints match across machines. See below. |
| `[coverage]` | Limits reported coverage and coverage-based test selection to the files matching `paths`. |
| `[[trigger]]` | Says which targets to build, test, or run when an event happens. See [Triggers](/guide/infrastructure/triggers). |
| `[test_selection]` | Adds or excludes (`!`) files whose change runs every test, with `tracked_files`. |

Package manifests that declare `[modules]`, `[reporting]`, `[local_cache]`, `[local_execution_state]`,
`[coverage]`, `[test_selection]`, `[[trigger]]`, `[toolchains.<name>]`, `[secret_providers.<name>]`, `[secret_fingerprints]`, `[flags.<name>]`,
`[config_settings.<name>]` or `[platforms.<name>]` are rejected. Keep shared module
and infrastructure configuration at the workspace root so every package sees
the same definitions.

See [Modules](/reference/modules/) and [Infrastructure](/guide/infrastructure/)
for the contracts owned by those tables.

### Toolchain instances

A `[toolchains.<name>]` entry selects one installation of a toolchain family,
such as one release of a compiler, and names the committed file that describes it. Target
kinds read that file while loading the graph instead of running the toolchain,
so a machine without the toolchain loads the same graph.

```toml
[toolchains.compiler-12]
family = "example-compiler"
select = { version = "12.4" }
platforms = ["linux-x86_64", "macos-arm64"]
components = ["runtime", "cross-arm64"]
facts = "toolchains/compiler-12.facts.json"
default = true
```

| Field | Meaning |
| --- | --- |
| `family` | The toolchain family a target kind defines. Required. |
| `select` | Fields the family uses to pick an installation, such as a version and build. |
| `platforms` | Execution platforms the facts cover: `linux-arm64`, `linux-x86_64`, `macos-arm64`, `macos-x86_64`, `windows-arm64` or `windows-x86_64`. |
| `components` | Separately installed parts the facts cover. Omit it to use the family's defaults. |
| `facts` | Workspace-relative path of the facts file. Required. |
| `default` | Marks the instance a target uses when its family has several and the target names none. At most one per family. |

A target uses the instance its `toolchain` attribute names, else the family's
only instance, else the one marked `default`. Loading fails when the facts file
is missing, edited by hand, or produced for a different `select`, `platforms`
or `components`, and the error names the command that regenerates it.

`struo edit toolchain <name>` adds, changes or removes an instance, keeping the
rest of the file, and rejects edits that would leave it invalid.
`struo query toolchain-facts` reports whether each instance's facts file is
valid, missing, stale or unsupported. `struo edit refresh-toolchain-facts`
regenerates and commits facts files, one instance at a time. Both it and
`struo query check-toolchain-facts` find the toolchain's installations, let
the family pick the one `select` names, hash its evidence and evaluate the
family's producer. A refresh runs on the host by default. `struo edit
refresh-toolchain-facts --executor <infrastructure>` measures on one worker of
that infrastructure's executor instead, so a machine without the toolchain can
refresh its facts; the executor must be one whose commands Struo supervises.
Every step runs on the same worker, which hashes only the installation the
family accepts. A refresh covers the platform it measures, so the instance
lists only that platform.

Verification checks the facts on two independent sources. `struo query
check-toolchain-facts` and `struo edit refresh-toolchain-facts --verify`
measure and produce on two sources at once and bypass every cache: the
infrastructure `--executor` names and the host, or two infrastructures when
`--executor` is given twice. The two sources must declare different image
identities. A Tuist sandbox's identity is the digest of the image it booted,
and the host's is its machine name and OS build. With no such pair, both fail
with `toolchain_facts_unverifiable` instead of checking a source against
itself. When the two records differ, both fail with
`toolchain_facts_disagree`, because the installations differ in something the
evidence does not cover or the family's producer is not deterministic. Each
result lists both sources' identities and record digests for a reviewer. Check
writes nothing and fails with `toolchain_facts_stale` when the agreed record
differs from the committed file; a verified refresh commits it.

#### Run toolchain actions remotely

Actions that use a toolchain run under the toolchain guard, which checks the
installation against the facts where the action runs. Only executors whose
commands Struo supervises can run them: the local host, and providers that say
so in their guide. Other executors reject them with
`toolchain_guard_unavailable`.

Most actions depend on where the toolchain is installed, so their cache keys
include its location. An executor declares where its workers install each
instance with `toolchain_roots` in its execution properties. Each entry is a
group that maps an instance to its root paths:

```toml
[infrastructure.execution.properties]
toolchain_roots = [
  { "compiler-12" = { home = "/opt/compiler-12.4" } },
  { "compiler-12" = { home = "/usr/local/compiler-12.4" } },
]
```

Struo uses the first group that names every root an action uses, and its paths
are part of the action's cache key. The guard accepts only those paths. When
the worker's installation is elsewhere or differs from the facts, the guard
reports `toolchain_unavailable` before the command runs, and Struo keys the
action again with the next group that covers it, looks it up in the cache and
places it there. The rejected group is skipped for the rest of the run. When no
group is left, the action fails with `toolchain_unavailable` and lists what each
group's worker had. An action that no group covers fails before it is placed. The roots a family declares
inside another root, such as a directory inside an application bundle, follow
the root they are in.

`[local_cache] max_size` sets the size the local cache is kept under. It takes
a byte count or a size such as `"50GB"` or `"8GiB"` (KB, MB, GB, and TB are
powers of 1000; KiB, MiB, GiB, and TiB are powers of 1024), and `0` turns
automatic cleanup off. A value that is not a size is rejected when the
manifest loads. It defaults to 20 GB, and the `STRUO_CACHE_MAX_SIZE`
environment variable overrides it:

```toml
[local_cache]
max_size = "50GB"
```

The local cache is shared by every workspace on the machine. When workspaces
set different values, the cleanup applies the value of the workspace whose
command started it, so prefer `STRUO_CACHE_MAX_SIZE` when one machine works
on several workspaces with different needs. See
[Keep the local cache bounded](/guide/local-execution/local-cache#keep-the-local-cache-bounded).

### Secret providers

A `[secret_providers.<name>]` entry names the secrets manager your team
already uses, so a secret can name an item in it instead of a command:

```toml
[secret_providers.team]
kind = "onepassword"
settings = { vault = "ci", account = "acme.1password.com" }
```

A secret then reads `secret_from_provider("team", "struo-bot/token")`. Struo
turns the reference into the manager's own command-line call and runs it on
the machine that needs the value, with the same rules as any command source:
the manager's CLI must be installed outside the workspace. Switching managers
means editing this entry, not every secret.

| `kind` | Reference | Settings |
| --- | --- | --- |
| `onepassword` | `op://vault/item/field`, or `item/field` with `vault` set | `account`, `vault` |
| `vault` | `path#field` in a KV secrets engine | `mount` (default `secret`), `kv_version` (`1` or `2`, default `2`), `address`, `namespace` |
| `aws_secrets_manager` | The secret's name or ARN | `region`, `profile` |
| `gcp_secret_manager` | `name`, or `name@version` (default `latest`) | `project` |

Every kind also takes `timeout_seconds`, 30 by default. A secret that should
use a different manager on some machines lists more sources, or
`secret_from_user_config()`; see [Secrets](/reference/modules/#secrets).
For choosing between managers and other sources, see
[Secret Sources](/guide/security/secret-sources).

### Secret fingerprints

Access records and `secret_caching = "identity"` name a secret value by its
fingerprint, an HMAC-SHA256 of the value. Machines produce the same
fingerprint for the same value only when they share the key:

```toml
[secret_fingerprints]
key_env = "STRUO_SECRET_FINGERPRINT_KEY"
```

`key_env` names an environment variable holding at least 32 bytes. Where it
is set, fingerprints are shared, and identity-keyed results can reach the
shared cache. Where it isn't, or without this table, Struo creates a key for
the machine under its state directory, and fingerprints and identity-keyed
results stay on that machine. Treat the key as a secret: anyone holding it
and the records can test a guessed value. See
[Access Records](/guide/security/access-records#fingerprints).

## Local execution state

Opt in from the root `struo.toml`:

```toml
[local_execution_state]
enabled = true
max_size = "2GiB"
```

`enabled` defaults to `false`. Enabling local execution state requires an
explicit positive `max_size`, either a byte count or a size using the same
units as `[local_cache]`. Missing budgets, zero, invalid sizes and unknown
fields fail manifest loading. A budget alone does not enable the feature.

Struo retains mutable compiler state within the workspace under `.struo/`.
This budget is separate from the machine-wide local cache budget. Growth
estimates and retention cleanup do not provide a hard filesystem quota;
compiler processes can exceed their estimates before runtime checks intervene.

Stateful actions and targets that depend on their results store their results
in the machine's local cache and never publish them to a remote cache. Other
checkouts on the same machine reuse those results when they reach the same
inputs. Each checkout keeps its own mutable compiler state; target kinds that
declare portable state can seed empty state on the first edit by cloning from
an idle compatible checkout on the same machine. Pure prerequisites remain
shareable everywhere. Local-state builds wait for a producer to
finish before releasing its dependents; independent actions still run
concurrently within the resource pool. Local execution state runs on Linux
and macOS, and seeding clones state copy-on-write where the filesystem
supports it, such as APFS, Btrfs and XFS. Struo refuses unsupported executor,
sandbox or platform combinations rather than dropping the state contract.

See [Rust and Cargo](/guide/graph/rust#local-incremental-compilation) for the
initial compiler subset and [Modules](/reference/modules/#local-execution-state)
for the target-kind declaration contract.

## Reporting privacy

Argument values are hashed by default. To allow names declared in the workspace
graph to appear as readable values in live run telemetry, opt in explicitly:

```toml
[reporting]
argv_privacy = "workspace"
```

Use `argv_privacy = "strict"` to keep the default. This setting does not make
arbitrary command arguments readable.

The target configuration defaults to the host. Set it explicitly when
analysis and dependency selection should describe another platform:

```toml
[workspace.configuration]
os = "linux"
arch = "arm64"
tokens = ["release"]
```

Struo normalizes common operating system and architecture names. For example,
`darwin` becomes `macos`, `arm64` becomes `aarch64`, and `amd64` becomes
`x86_64`. The ordered selection tokens include the most specific
operating-system and architecture combinations, their aliases, the individual
values, the additional `tokens`, and `default`. Use `struo query workspace` to
inspect the exact configuration seen by target kinds.

`struo build`, `struo lint`, `struo run`, and `struo test` accept `--config`
overrides that layer on top of these workspace defaults for a single
invocation. See the [configurations guide](/guide/graph/configuration) for
the override model, precedence, and how outputs stay separated.

Flags, config settings, and platforms extend the configuration with more
tokens:

```toml
[flags.mode]
type = "string"            # "bool", "string", or "int"
default = "fastbuild"
values = ["fastbuild", "dbg", "opt"]   # strings only, optional

[config_settings.linux_opt]
match_all = ["linux", "mode=opt"]

[platforms.linux_arm]
os = "linux"
arch = "aarch64"
tokens = ["musl"]
flags = { mode = "opt" }
```

| Table | Field | Meaning |
| --- | --- | --- |
| `[flags.<name>]` | `type` | `bool`, `string`, or `int`. |
| `[flags.<name>]` | `default` | The value when no `--config <name>=...` is given, of the flag's type. |
| `[flags.<name>]` | `values` | For string flags, the allowed values. Omit it to allow any string. |
| `[config_settings.<name>]` | `match_all` | Tokens that must all be active. Entries shaped like `<flag>=<value>` must name a declared flag and an allowed value. |
| `[platforms.<name>]` | `os`, `arch` | Operating system and architecture, normalized as above. Either may be omitted. |
| `[platforms.<name>]` | `tokens` | Extra tokens the platform adds. |
| `[platforms.<name>]` | `flags` | Flag values the platform sets, checked against each flag. |

Each flag adds the token `<name>=<value>` after the platform tokens and before
the additional `tokens`. A matching config setting adds its name ahead of every
other token, so it wins in a `select`. Flag, config setting, and platform names
use letters, digits, `_`, `-`, and `.`; a flag cannot be named `os`, `arch`,
`token`, or `platform`. In `struo.star`, `string_flag`, `bool_flag`, and
`int_flag` (with `name`, `build_setting_default`, and for strings `values`),
`config_setting`, and `platform` write these tables.

Tuist provides both execution and shared caching. Bind each capability
independently, naming the same infrastructure for both:

```toml
[infrastructures.tuist]
kind = "tuist"
account = "acme"
project = "app"

[infrastructure.cache]
provider = "tuist"

[infrastructure.execution]
provider = "tuist"
```

Any Bazel Remote Execution API service provides the same two capabilities with
`kind = "reapi"`:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"
instance_name = "main"
auth = { kind = "bearer", token_env = "REMOTE_TOKEN" }
platform = { OSFamily = "linux" }
```

See [Bazel Remote APIs](/guide/infrastructure/reapi) for every field.

The provider name is a workspace policy label. Script headers and command-line
options select it by name without coupling the script to a provider. See
[Remote Execution](/guide/infrastructure/remote-execution) and the
[Tuist guide](/guide/infrastructure/tuist).

## Tuist settings

Fields of an infrastructure with `kind = "tuist"`:

| Field | Meaning |
| --- | --- |
| `account` | The Tuist account that owns the project. |
| `project` | The Tuist project. Use the same one for the cache and for execution. |
| `execution_image` | The Linux worker image to require, such as `"sha-..."`. Without it, Struo uses the image Tuist currently runs, and actions run again after Tuist updates it. With it, builds fail instead. |

Fields of `[infrastructure.execution.properties.sandbox]`, which selects macOS
sandboxes instead of Linux workers:

| Field | Meaning |
| --- | --- |
| `xcode` | Exact Xcode version, from those Tuist offers. Defaults to Tuist's default. |
| `os` | macOS release, such as `macos-26`, when Tuist offers that Xcode on several. |
| `memory_gb` | Sandbox memory: 8, 16 or 24. |
| `lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 60. |

Environment variables:

| Variable | Meaning |
| --- | --- |
| `TUIST_TOKEN` | An account token to sign in with. The `ci` scope group covers the cache and live runs. For single scopes, the cache needs `project:cache:read` and `project:cache:write`, and live runs need `project:runs:write`. |
| `TUIST_OIDC_TOKEN` | An OpenID Connect identity token, for runners where Struo can't find one itself. It finds one on GitHub Actions, CircleCI, Bitrise, and in Amp orbs. |
| `TUIST_OIDC_ACCOUNT` | The Tuist account to use when the identity is connected to several. |
| `TUIST_CACHE_ENDPOINT` | Replaces the shared cache address, for a machine that reaches Tuist through another one. Remote workers must read from the same cache. |
| `TUIST_EXECUTION_ENDPOINT` | Replaces the remote execution address. |
| `STRUO_WORKER_TOOLCHAIN_GUARD` | Only for a Struo you built from source: an Apple silicon build of its toolchain guard, which macOS sandboxes need. |

Rules for remote actions:

| | Linux workers | macOS sandboxes |
| --- | --- | --- |
| Platform | `linux/amd64` | The selected macOS and Xcode |
| Denied network access | Fails | Works |
| Timeout | At most ten minutes | At most `lifetime_minutes` |
| Changed storage of symbolic links in outputs | Works | Fails |

An action on a Linux worker that sets no `PATH` gets
`/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`. When all workers
are busy, it waits for up to fifteen minutes. When its command fails, Struo still
downloads the outputs it wrote. Tuist can run an action more than once, for
example after a restart.

A published artifact and its dependencies can be up to 20 GiB.

## Targets

The root manifest and package manifests can declare one or more targets:

```toml
[[target]]
name = "hello"
kind = "rust_binary"
srcs = ["src/**/*.rs"]
deps = ["../greeting/greeting"]

[target.attrs]
crate_root = "src/main.rs"
edition = "2024"
```

Every target accepts these common fields:

| Field | Required | Meaning |
| --- | --- | --- |
| `name` | yes | Name unique within the package. |
| `kind` | yes | Target kind that defines attributes, dependencies, providers, and verbs. |
| `srcs` | no | Package-relative source paths or glob patterns, or a [`select`](/guide/graph/configuration#choose-values-with-select) or `concat` of them, picked when the graph loads. Paths starting with `.struo/` refer to runtime state at the workspace root. |
| `deps` | no | Target identifiers consumed by this target. |
| `dependencies` | no | Named dependency roles declared by the target kind. Each role contains target identifiers and validates its own provider contract. |
| `visibility` | no | Consumers allowed to depend on this target. An empty list is public. |
| `target_compatible_with` | no | Configuration tokens that must all be active for the target to build, or a `select` of such lists. The token `incompatible` is never active. A target that is incompatible, or depends on one that is, is skipped when Struo picks targets and fails when named directly. See [Limit where targets build](/guide/graph/configuration#limit-where-targets-build). |
| `attrs` | no | Target-kind-specific values validated against the selected schema. |

Unknown manifest fields are rejected. Use
[`struo query schema <kind>`](/reference/cli/query/schema) to inspect the
attributes and dependency contracts accepted by a target kind.

Use `deps` for the target kind's default dependency role. Use
`[target.dependencies]` when the schema exposes more precise roles:

```toml
[[target]]
name = "app"
kind = "rust_binary"
deps = ["./library"]

[target.dependencies]
proc_macro_deps = ["./derive"]
link_deps = ["./native"]
```

Validation checks each role against its matching schema entry. Analysis keeps
`deps` in declared order and exposes the other roles separately, so a target
kind can distinguish compiler plug-ins, runtime-only dependencies, native
links, and other semantics without hardcoding them in Struo.
Target kinds can also set minimum and maximum counts for each role. Validation
reports an attribute-scoped repair before an edit can commit too few or too
many dependencies.

### System dependencies

Use `name` for the local target and `attrs.package` for the versioned package
from `struo query schema system_dependency`:

```toml
[[target]]
name = "musl"
kind = "system_dependency"
attrs.package = "musl-1.2.5-x86_64-linux"
```

Only [targets that use the dependency](/guide/graph/system-dependencies)
need to refer to `musl`.

## Target Identifiers

A target identifier combines its package path and target name. A target named
`hello` in `apps/hello/struo.toml` has the identifier `apps/hello/hello`. A
target in the root manifest uses its name directly.

Dependency references resolve as follows:

- `packages/logging/logging` is relative to the workspace root.
- `./support` is relative to the package containing the current manifest.
- `../shared/shared` moves from the current package to a sibling package.

Use one of these identifiers with `struo query target`, `struo build`, `struo
run`, and `struo test`.

Target-valued entries under `[target.attrs]` use the same normalization rules.
`struo query validate-workspace` checks that these references resolve to a
declared target, and `struo build`, `struo run`, and `struo test` stop with
the same `missing_dependency` diagnostic before building a target whose
dependency does not resolve. When the package also declares a target with the
missing name, the diagnostic suggests its `./` reference.

## Visibility

Targets are public unless `visibility` restricts them:

```toml
[[target]]
name = "Core"
kind = "rust_library"
visibility = ["package:apps/client", "subtree:tools", "tests/CoreTests"]
```

Each entry grants access to one class of consumer:

- `public` grants access to every target.
- `private` grants access to targets in the same package.
- `package:apps/client` grants access to targets in that exact package.
- `subtree:tools` grants access to targets in `tools` and its child packages.
- `tests/CoreTests` grants access to one exact target.

A package can set the visibility of every target that does not set its own:

```toml
[package]
default_visibility = ["private"]
```

Exact targets use the same workspace-relative and package-relative
normalization as dependencies. Complete-workspace validation returns
`invalid_visibility` for malformed entries and `dependency_not_visible` when a
dependency edge crosses the declared boundary.

## Conditional Values

Target kinds can accept `select` values for configurable attributes. A target
can also select dependencies for the workspace target configuration:

```toml
[target.deps.select]
macos = ["./apple_support"]
linux = ["./linux_support"]
default = ["./portable_support"]
```

The target-kind schema reports both `configurable` and `implemented` for every
attribute. Validation rejects `select` on a non-configurable attribute and
rejects an unavailable compatibility attribute marked `implemented = false`.
Schemas can also report `allowed_values` for string attributes. Validation
rejects other values with the target, attribute, and accepted replacements.
Schemas can report `disallowed_values` when only a small reserved set should
be rejected. Validation ignores surrounding whitespace for those comparisons
and reports an attribute-scoped replacement before analysis.
Generic target kinds use the tokens returned by `struo query workspace`.
Ecosystem target kinds can add their own tokens and restrictions.

## Inspect

Use the graph before running work:

```sh
struo query targets
struo query target apps/hello/hello
struo query schema rust_binary
```

These commands show resolved target identifiers, selected target kinds,
dependencies, verbs, and accepted attributes.
