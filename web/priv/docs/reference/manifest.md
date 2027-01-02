# `struo.star` Manifest

A workspace has one `struo.star`, at its root. It holds the settings of the whole
repository and declares its targets. [Syntax](/guide/syntax) introduces the language it's
written in.

Script execution metadata does not belong in the manifest. Annotated scripts
keep their contract in `# struo` headers described by
[Scripts](/guide/scripted/).

## Directories

`directory(path, declare, *args, **kwargs)` calls the function `declare` with the
remaining arguments. The targets it declares belong to the directory `path`: their
identifiers start with it, and their files and `./` references are relative to it.

```starlark
def greeting():
    rust_library(name = "greeting", srcs = ["src/lib.rs"], edition = "2024")

directory("crates/greeting", greeting)
```

`path` is relative to the workspace root and cannot leave it. Calls to `directory` with
the same path add to the same directory. [Settings](#settings) cannot be declared inside
one.

Struo reads the root `struo.star` and the files it
[loads](/guide/syntax#split-the-file). It ignores a
`struo.star` in a subdirectory, but can still discover [native projects](#native-projects) there.

## Native projects

Struo reads projects such as a `Cargo.toml` or a `mix.exs` without configuration when they
are in the workspace root. `projects` names other directories to look in:

```starlark
workspace(
    projects = [".", "ios", "services/*"],
    exclude = ["go.mod"],
)
```

| Field | Meaning |
| --- | --- |
| `projects` | Directories relative to the workspace root, or patterns that match them. `.` is the root itself. Defaults to `["."]`. |
| `exclude` | Files or directories to ignore, relative to the workspace root. `exclude = ["go.mod"]` ignores the Go module in the root, and `exclude = ["ios/Demos"]` ignores that directory and everything below it. |

A pattern such as `services/*` is the only setting that makes Struo list directories.

## Settings

These functions configure the workspace. Call them outside `directory(...)`:

| Function | Purpose |
| --- | --- |
| `workspace(projects, exclude)` | Names the [native projects](#native-projects) to read. |
| `workspace(configuration)` | Selects the target operating system, architecture, and additional configuration tokens. |
| `bool_flag`, `string_flag`, `int_flag` | Declare a typed flag that `--config <name>=<value>` sets and that adds the token `<name>=<value>`. See [flags](#flags-config-settings-and-platforms). |
| `config_setting` | Names a set of tokens that must all be active; the name becomes a token when they are. |
| `platform` | Names an operating system, architecture, flag values, and tokens that `--config platform=<name>` applies. |
| `reporting` | Controls whether workspace names may appear in live run argument telemetry. |
| `modules` | Names files in `paths` that define target kinds which `struo.star` doesn't call itself. To call a kind, `load` it. See [Loading Project Modules](/reference/modules/#loading-project-modules). |
| `infrastructure` | Declares a named infrastructure provider. |
| `use_infrastructure` | Chooses the provider for the shared `cache`, for remote `execution`, for the `orchestrator` that remote builds and tests are run from, and for publishing `artifacts`. |
| `local_cache` | Caps the local cache on this machine with `max_size`. |
| `local_execution_state` | Opts into managed workspace-local compiler state with an explicit disk budget. |
| `toolchain` | Selects one installation of a toolchain family and names its committed facts file. |
| `secret_provider` | Names the secrets manager a `secret_from_provider` source reads from. |
| `secret_fingerprints` | Names the variable holding the key that makes secret fingerprints match across machines. |
| `coverage` | Limits reported coverage and coverage-based test selection to the files matching `paths`. |
| `trigger` | Says which targets to build, test, or run when an event happens. See [Triggers](/guide/infrastructure/triggers). |
| `test_selection` | Adds or excludes (`!`) files whose change runs every test, with `tracked_files`. |

Call each of them at most once, except the ones that take a `name` and `trigger`.

See [Modules](/reference/modules/) and [Infrastructure](/guide/infrastructure/)
for the contracts these settings refer to.

### Toolchain instances

A `toolchain` call selects one installation of a toolchain family,
such as one release of a compiler, and names the committed file that describes it. Target
kinds read that file while loading the graph instead of running the toolchain,
so a machine without the toolchain loads the same graph.

```starlark
toolchain(
    name = "compiler-12",
    family = "example-compiler",
    select = {"version": "12.4"},
    platforms = ["linux-x86_64", "macos-arm64"],
    components = ["runtime", "cross-arm64"],
    facts = "toolchains/compiler-12.facts.json",
    default = True,
)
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
so in their documentation. Other executors reject them with
`toolchain_guard_unavailable`.

Most actions depend on where the toolchain is installed, so their cache keys
include its location. An executor declares where its workers install each
instance with `toolchain_roots` in its execution properties. Each entry is a
group that maps an instance to its root paths:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "toolchain_roots": [
                {"compiler-12": {"home": "/opt/compiler-12.4"}},
                {"compiler-12": {"home": "/usr/local/compiler-12.4"}},
            ],
        },
    },
)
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

### Local cache

`local_cache(max_size = ...)` sets the size the local cache is kept under. It takes
a byte count or a size such as `"50GB"` or `"8GiB"` (KB, MB, GB, and TB are
powers of 1000; KiB, MiB, GiB, and TiB are powers of 1024), and `0` turns
automatic cleanup off. A value that is not a size is rejected when the
manifest loads. It defaults to 20 GB, and the `STRUO_CACHE_MAX_SIZE`
environment variable overrides it:

```starlark
local_cache(max_size = "50GB")
```

The local cache is shared by every workspace on the machine. When workspaces
set different values, the cleanup applies the value of the workspace whose
command started it, so prefer `STRUO_CACHE_MAX_SIZE` when one machine works
on several workspaces with different needs. See
[Keep the local cache bounded](/guide/local-execution/local-cache#keep-the-local-cache-bounded).

### Secret providers

A `secret_provider` call names the secrets manager your team
already uses, so a secret can name an item in it instead of a command:

```starlark
secret_provider(
    name = "team",
    kind = "onepassword",
    settings = {"vault": "ci", "account": "acme.1password.com"},
)
```

A secret then reads `secret_from_provider("team", "struo-bot/token")`. Struo
turns the reference into the manager's own command-line call and runs it on
the machine that needs the value, with the same rules as any command source:
the manager's CLI must be installed outside the workspace. Switching managers
means editing this call, not every secret.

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

```starlark
secret_fingerprints(key_env = "STRUO_SECRET_FINGERPRINT_KEY")
```

`key_env` names an environment variable holding at least 32 bytes. Machines
that share the key can compare fingerprints and share identity-keyed results.
Without this call or when the variable is unset, Struo creates a key in the
machine's state directory. The key and identity-keyed results stay local.
You can compare fingerprints only across runs on that machine.

In either case, live run reports can include fingerprints when the provider
supports [access records](/guide/security/secrets#where-records-go).
Treat the [fingerprint key](/guide/security/secrets#fingerprints) as a
secret: anyone holding it and the records can test a guessed value.

## Local execution state

Some compilers do less work when they keep their own files between builds. Struo
keeps them for commands that can also build without them, which today means
[Rust](/guide/graph/rust#local-incremental-compilation), on Linux and macOS and
outside CI. Use `local_execution_state` to change that:

```starlark
local_execution_state(enabled = True, max_size = "2GiB")
```

| Setting | What keeps state |
| --- | --- |
| Not set | Commands that can build without it |
| `enabled = True` | Every kind that supports it, also in CI |
| `enabled = False` | Nothing |

Without the setting, the files take up to about 10 GiB in each workspace. `enabled`
defaults to `False` when you call `local_execution_state` without it.
`enabled = True` requires an explicit positive `max_size`, either a byte count or a
size using the same units as `local_cache`. Missing budgets, zero, invalid sizes and
unknown fields fail manifest loading. It also makes builds of the same workspace wait
for each other. Without the setting, a build that finds the state in use runs the
ordinary commands instead.

Without the setting, Struo on Linux also fills the state in the background after a
build, so the first edit is as fast as later ones. This runs at the lowest priority, for
up to ten minutes, and pauses while other programs need the processor. Checkouts that share
a local cache take turns. It stops when another build of the workspace starts, when the
workspace is deleted, or when memory or disk space runs low. It never runs in CI. Set the
`STRUO_WARM_UP` environment variable to `0` to turn it off and keep the state. On macOS it
can't pause, so it is off unless you set `STRUO_WARM_UP` to `1`.

The same process first stores outputs of 64 MiB or more in the local cache, so that the build
doesn't wait for them. If you build again before it has stored one, undoing your edit runs the
command again instead of restoring that output. A container that exits right after the build
stops this process too. Set `STRUO_WARM_UP` to `0` there, unless it runs in CI, so that the
build stores every output itself.

Struo retains mutable compiler state within the workspace under `.struo/`.
This budget is separate from the machine-wide local cache budget. Growth
estimates and retention cleanup do not provide a hard filesystem quota;
compiler processes can exceed their estimates before runtime checks intervene.

Stateful actions, and actions that read their results, store their results
in the machine's local cache and never publish them to a remote cache. A command
that can also build without state first looks for a shared result. On a miss it
uses state only when this checkout has built the same target before, so first
builds stay shareable. Other
checkouts on the same machine reuse those results when they reach the same
inputs. Each checkout keeps its own mutable compiler state; target kinds that
declare portable state can seed empty state on the first edit by cloning from
an idle compatible checkout on the same machine. Pure prerequisites remain
shareable everywhere. Local-state builds wait for a producer to
finish before releasing its dependents; independent actions still run
concurrently within the resource pool. Local execution state runs on Linux
and macOS, and seeding clones state copy-on-write where the filesystem
supports it, such as APFS, Btrfs and XFS.

Builds in a sandbox or on other computers don't use compiler state. They run the
ordinary commands and share their results, with the same `struo.star`.

See [Rust and Cargo](/guide/graph/rust#local-incremental-compilation) for the
initial compiler subset and [Modules](/reference/modules/#local-execution-state)
for the target-kind declaration contract.

## Reporting privacy

Argument values are hashed by default. To allow names declared in the workspace
graph to appear as readable values in live run telemetry, opt in explicitly:

```starlark
reporting(argv_privacy = "workspace")
```

Use `argv_privacy = "strict"` to keep the default. This setting does not make
arbitrary command arguments readable.

## Target configuration

The target configuration defaults to the host. Set it explicitly when
analysis and dependency selection should describe another platform:

```starlark
workspace(
    configuration = {"os": "linux", "arch": "arm64", "tokens": ["release"]},
)
```

Struo normalizes common operating system and architecture names. For example,
`darwin` becomes `macos`, `arm64` becomes `aarch64`, and `amd64` becomes
`x86_64`. The ordered selection tokens include the most specific
operating-system and architecture combinations, their aliases, the individual
values, the additional `tokens`, and `default`. Use `struo query workspace` to
inspect the exact configuration seen by target kinds.

`struo build`, `struo lint`, `struo run`, and `struo test` accept `--config`
overrides that layer on top of these workspace defaults for a single
invocation. See the [configurations page](/guide/graph/configuration) for
the override model, precedence, and how outputs stay separated.

### Flags, config settings, and platforms

Flags, config settings, and platforms extend the configuration with more
tokens:

```starlark
string_flag(
    name = "mode",
    values = ["fastbuild", "dbg", "opt"],
    build_setting_default = "fastbuild",
)

config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])

platform(
    name = "linux_arm",
    os = "linux",
    arch = "aarch64",
    tokens = ["musl"],
    flags = {"mode": "opt"},
)
```

| Function | Field | Meaning |
| --- | --- | --- |
| `bool_flag`, `string_flag`, `int_flag` | `build_setting_default` | The value when no `--config <name>=...` is given, of the flag's type. |
| `string_flag` | `values` | The allowed values. Omit it to allow any string. |
| `config_setting` | `match_all` | Tokens that must all be active. Entries shaped like `<flag>=<value>` must name a declared flag and an allowed value. |
| `platform` | `os`, `arch` | Operating system and architecture, normalized as above. Either may be omitted. |
| `platform` | `tokens` | Extra tokens the platform adds. |
| `platform` | `flags` | Flag values the platform sets, checked against each flag. |

Each flag adds the token `<name>=<value>` after the platform tokens and before
the additional `tokens`. A matching config setting adds its name ahead of every
other token, so it wins in a `select`. Flag, config setting, and platform names
use letters, digits, `_`, `-`, and `.`; a flag cannot be named `os`, `arch`,
`token`, or `platform`.

## Infrastructure

`infrastructure` describes a provider, and `use_infrastructure` says what to use it
for. The `kind` decides which other fields a provider takes; the page of
[each provider](/guide/infrastructure/#available-providers) lists them. Tuist can hold
the shared cache and run commands, so this example names it for both:

```starlark
infrastructure(
    name = "tuist",
    kind = "tuist",
    account = "acme",
    project = "app",
)

use_infrastructure(
    cache = {"provider": "tuist"},
    execution = {"provider": "tuist"},
)
```

Use `kind = "reapi"` for a Bazel Remote Execution API service. You can bind
it for caching alone or also for execution if the service supports it:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    instance_name = "main",
    auth = {"kind": "bearer", "token_env": "REMOTE_TOKEN"},
    platform = {"OSFamily": "linux"},
)
```

See [Bazel Remote APIs](/guide/infrastructure/reapi) for every field.

You choose the `name`. Script headers and command-line options refer to it, so a
script doesn't change when the provider behind the name does. See
[Remote Execution](/guide/infrastructure/remote-execution) and the
[Tuist page](/guide/infrastructure/tuist).

## Tuist settings

Fields of an infrastructure with `kind = "tuist"`:

| Field | Meaning |
| --- | --- |
| `account` | The Tuist account that owns the project. |
| `project` | The Tuist project. Use the same one for the cache and for execution. |
| `execution_image` | The Linux worker image to require, such as `"sha-..."`. Without it, Struo uses the image Tuist currently runs, and actions run again after Tuist updates it. With it, builds fail instead. |

Fields of `use_infrastructure(execution = {"properties": {"sandbox": {...}}})`, which
selects macOS sandboxes instead of Linux workers:

| Field | Meaning |
| --- | --- |
| `xcode` | Exact Xcode version, from those Tuist offers. Defaults to Tuist's default. |
| `os` | macOS release, such as `macos-26`, when Tuist offers that Xcode on several. |
| `memory_gb` | Sandbox memory: 8, 16 or 24. |
| `lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 60. |

Fields of `use_infrastructure(orchestrator = {"properties": {...}})`, which sizes the
Linux sandbox used as the
[orchestrator](/guide/infrastructure/remote-execution#run-struo-next-to-the-workers):

| Field | Meaning |
| --- | --- |
| `memory_gb` | Sandbox memory: 4, 8 or 16. Defaults to 4. |
| `lifetime_minutes` | Longest a sandbox may live, from 5 to 1440 minutes. Defaults to 120. |

Environment variables:

| Variable | Meaning |
| --- | --- |
| `TUIST_TOKEN` | An account token to sign in with. The `ci` scope group covers the cache and live runs. For single scopes, the cache needs `project:cache:read` and `project:cache:write`, and live runs need `project:runs:write`. |
| `TUIST_OIDC_TOKEN` | An OpenID Connect identity token, for runners where Struo can't find one itself. It finds one on GitHub Actions, CircleCI, Bitrise, and in Amp orbs. |
| `TUIST_OIDC_ACCOUNT` | The Tuist account to use when the identity is connected to several. |
| `TUIST_CACHE_ENDPOINT` | Replaces the shared cache address, for a machine that reaches Tuist through another one. Remote workers must read from the same cache. |
| `TUIST_EXECUTION_ENDPOINT` | Replaces the remote execution address. |
| `STRUO_ORCHESTRATOR_BINARY` | The `linux/x86_64` Struo that is sent to the orchestrator, with the toolchain guards beside it. By default Struo sends itself, or on another platform downloads that build of its own release. Needed there for a Struo you built from source. |
| `STRUO_WORKER_TOOLCHAIN_GUARD` | The Apple silicon build of the toolchain guard, which macOS sandboxes need. Struo releases include it, so set this only for a Struo you built from source or for an [SDK](/reference/sdk#pinned-toolchains). |

Rules for remote actions:

| | Linux workers | macOS sandboxes |
| --- | --- | --- |
| Platform | `linux/amd64` | The selected macOS and Xcode |
| Denied network access | Fails | Works |
| Timeout | At most ten minutes | At most `lifetime_minutes` |
| Changed storage of symbolic links in outputs | Fails | Fails |

An action on a Linux worker that sets no `PATH` gets
`/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`. When all workers
are busy, it waits for up to fifteen minutes. When its command fails, Struo still
downloads the outputs it wrote. Tuist can run an action more than once, for
example after a restart.

A published artifact and its dependencies can be up to 20 GiB.

## Targets

A target is a call to its kind:

```starlark
rust_binary(
    name = "hello",
    srcs = ["src/**/*.rs"],
    deps = ["crates/greeting/greeting"],
    crate_root = "src/main.rs",
    edition = "2024",
)
```

Every target accepts these common fields:

| Field | Required | Meaning |
| --- | --- | --- |
| `name` | yes | Name unique within the directory. |
| `srcs` | no | Package-relative source paths or glob patterns, or a [`select`](/guide/graph/configuration#choose-values-with-select) of them, picked when the graph loads. Paths starting with `.struo/` refer to runtime state at the workspace root. |
| `deps` | no | Target identifiers consumed by this target. |
| `dependencies` | no | Named dependency roles declared by the target kind. Each role contains target identifiers and validates its own provider contract. |
| `visibility` | no | Consumers allowed to depend on this target. An empty list is public. |
| `target_compatible_with` | no | Configuration tokens that must all be active for the target to build, or a `select` of such lists. The token `incompatible` is never active. A target that is incompatible, or depends on one that is, is skipped when Struo picks targets and fails when named directly. See [Limit where targets build](/guide/graph/configuration#limit-where-targets-build). |
| `exec_properties` | no | What the machine that runs the target's commands must have, as strings. `OSFamily` and `Arch` name its system; your provider documents the others. Changing them runs the target again. Without `--remote`, the target fails unless this computer is that system. See [Choose a machine for each target](/guide/infrastructure/remote-execution#choose-a-machine-for-each-target). |

Every other argument is a setting of the target kind, validated against its schema. When a
setting has the name of one of these fields, pass it as `attrs = {"name": ...}`. Use
[`struo query schema <kind>`](/reference/cli/query/schema) to inspect the
attributes and dependency contracts accepted by a target kind.

Use `deps` for the target kind's default dependency role. Use
`dependencies` when the schema exposes more precise roles:

```starlark
rust_binary(
    name = "app",
    deps = ["./library"],
    dependencies = {"proc_macro_deps": ["./derive"], "link_deps": ["./native"]},
)
```

Validation checks each role against its matching schema entry. Analysis keeps
`deps` in declared order and exposes the other roles separately, so a target
kind can distinguish compiler plug-ins, runtime-only dependencies, native
links, and other semantics without hardcoding them in Struo.
Target kinds can also set minimum and maximum counts for each role. Validation
reports an attribute-scoped repair before an edit can commit too few or too
many dependencies.

### System dependencies

Use `name` for the local target and `package` for the versioned package
from `struo query schema system_dependency`:

```starlark
system_dependency(name = "musl", package = "musl-1.2.5-x86_64-linux")
```

Only [targets that use the dependency](/guide/tools)
need to refer to `musl`.

## Target Identifiers

A target identifier combines its package path and target name. A target named
`hello` in `directory("apps/hello", ...)` has the identifier `apps/hello/hello`. A
target declared outside a directory uses its name directly.

Dependency references resolve as follows:

- `packages/logging/logging` is relative to the workspace root.
- `./support` is relative to the directory that declares the target.
- `../shared/shared` moves from the current package to a sibling package.

Use one of these identifiers with `struo query target`, `struo build`, `struo
run`, and `struo test`.

Settings that name targets use the same normalization rules.
`struo query validate-workspace` checks that these references resolve to a
declared target, and `struo build`, `struo run`, and `struo test` stop with
the same `missing_dependency` diagnostic before building a target whose
dependency does not resolve. When the package also declares a target with the
missing name, the diagnostic suggests its `./` reference.

## Visibility

Targets are public unless `visibility` restricts them:

```starlark
rust_library(
    name = "Core",
    visibility = ["package:apps/client", "subtree:tools", "tests/CoreTests"],
)
```

Each entry grants access to one class of consumer:

- `public` grants access to every target.
- `private` grants access to targets in the same package.
- `package:apps/client` grants access to targets in that exact package.
- `subtree:tools` grants access to targets in `tools` and its child packages.
- `tests/CoreTests` grants access to one exact target.

A directory can set the visibility of every target that does not set its own. Call
`package` before its first target:

```starlark
package(default_visibility = ["private"])
```

Exact targets use the same workspace-relative and package-relative
normalization as dependencies. Complete-workspace validation returns
`invalid_visibility` for malformed entries and `dependency_not_visible` when a
dependency edge crosses the declared boundary.

## Conditional Values

Target kinds can accept `select` values for configurable attributes. A target
can also select dependencies for the workspace target configuration:

```starlark
deps = select({
    "macos": ["./apple_support"],
    "linux": ["./linux_support"],
    "default": ["./portable_support"],
}),
```

The target-kind schema reports both `configurable` and `implemented` for every
attribute. Validation rejects `select` on a non-configurable attribute and
rejects an unavailable compatibility attribute marked `"implemented": false`.
Schemas can also report `allowed_values` for string attributes. Validation
rejects other values with the target, attribute, and accepted replacements.
Schemas can report `disallowed_values` when only a small reserved set should
be rejected. Validation ignores surrounding whitespace for those comparisons
and reports an attribute-scoped replacement before analysis.
Generic target kinds use the tokens returned by `struo query workspace`.
Ecosystem target kinds can add their own tokens and restrictions.

## Functions in the file

`struo.star` and the files it loads can use `if`, `for` and f-strings such as
`f"{name}_test"` at the top level. Files that define target kinds follow the standard
Starlark dialect, where `if` and `for` work only inside functions.

| Function | Returns |
| --- | --- |
| `glob(patterns, exclude = [])` | The files of the directory that match, without those that match `exclude`. Struo notices when a file starts or stops matching. |
| `glob(..., exclude_directories = 0)` | Matching directories as well as files. |
| `glob(..., allow_empty = False)` | The same files, but loading fails when a pattern matches nothing. |
| `package_name()` | The directory being declared, such as `crates/greeting`. |
| `select({...})` | A value chosen by configuration. `+` joins it to a list, a string or another `select`. |

### Functions from Bazel

Macros written for Bazel can keep these calls:

| Function | What it does |
| --- | --- |
| `native.<kind>(...)` | Declares a target of a built-in kind, or of one the file loads. |
| `native.glob`, `native.package_name()` | The same as `glob` and `package_name()`. |
| `native.repository_name()` | Returns `"@"`. |
| `native.existing_rules()` | Returns the targets declared so far in the directory, by name. |
| `native.existing_rule(name)` | Returns one of them, or `None`. |
| `depset(direct, transitive = [...], order = "default")` | Collects items across macros. `.to_list()` returns each item once, in `default`, `postorder`, `preorder` or `topological` order. Pass the list to a target, not the depset. |

This macro declares a shared target only once, however often it is called:

```starlark
def c_lib_once(name, srcs):
    if native.existing_rule(name) == None:
        native.c_library(name = name, srcs = srcs)
```

In `visibility`, `//visibility:public` and `//visibility:private` mean `public` and
`private`.

## Inspect

These queries read the graph without running a build. Some projects only
reveal their targets during the first build. If Struo says the targets aren't
known yet, run `struo build` and retry the query. If you only have read access,
report that discovery is incomplete rather than treating the project as empty.

```sh
struo query targets
struo query target apps/hello/hello
struo query schema rust_binary
```

These commands show resolved target identifiers, selected target kinds,
dependencies, verbs, and accepted attributes.
