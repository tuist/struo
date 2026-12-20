# Build Configurations

Build the same Struo target for different platforms, architectures, or build
modes with workspace defaults, `--config` overrides, and `select`, each with
its own cached outputs.

The manifest stays the same; the configuration decides which `select` branch
a target uses and which platform and tokens its target kind builds for. The
effective configuration is part of a target's identity, so two configurations
never share outputs or cache entries.

## Declare workspace defaults

The root `struo.toml` sets the configuration every invocation starts from:

```toml
[workspace.configuration]
os = "linux"
arch = "arm64"
tokens = ["release"]
```

Struo normalizes common names (`darwin` to `macos`, `arm64` to `aarch64`,
`amd64` to `x86_64`), derives selection tokens from the operating system and
architecture, then appends the extra `tokens` and `default`. Inspect the
resolved set:

```sh
struo query workspace
```

The [manifest reference](/reference/manifest) describes the table and
normalization in full.

## Override per invocation

Pass `--config KEY=VALUE` to `struo build`, `struo lint`, `struo run`, or
`struo test` to change the configuration for one invocation. Recognized keys
are `os`, `arch`, `token`, `platform`, and the name of every
[declared flag](#declare-typed-flags):

```sh
struo build apps/Support --config os=ios --config arch=arm64
struo build apps/Support --config token=simulator
struo build apps/Support --config mode=opt
```

A named [platform](#name-platforms) applies first. `os` and `arch` then replace
its values or the workspace defaults, a flag key sets that flag, and each
`token` is appended to the selection tokens. An unknown key fails with the list
of valid keys. When an override changes the operating system or
architecture, Struo derives the platform tokens again so stale tokens do not
survive. Only the resulting values affect target identity, not the flags that
produced them.

Building the same target under two configurations from one checkout keeps
both results:

```sh
struo build apps/Support                         # default configuration
struo build apps/Support --config token=release  # separate, scoped outputs
```

Repeating an invocation with the same overrides reports a cache hit, and an
invocation without overrides is unaffected.

## Choose values with select

Configurable attributes, sources, and dependencies use `select` to vary by
token. A target can choose its dependencies for the configured platform:

```toml
[target.deps.select]
macos = ["./apple_support"]
linux = ["./linux_support"]
default = ["./portable_support"]
```

Sources and attributes can do the same inline:

```toml
srcs = { select = { linux = ["epoll.c"], default = ["poll.c"] } }
```

An attribute goes under `[target.attrs]`:

```toml
[target.attrs]
sdk_frameworks = { select = { ios = ["UIKit"], macos = ["AppKit"] } }
```

To add values that depend on different tokens, list the parts under `concat`.
Each part is a list or a select of lists, and Struo joins the parts it picks.
Strings work the same way: when every part is a string or a select of strings,
Struo joins the picked strings into one:

```toml
[target.attrs]
copts = { concat = [
    ["-Wall"],
    { select = { release = ["-O2"], default = ["-O0"] } },
    { select = { linux = ["-fPIC"], default = [] } },
] }
```

The configuration's tokens are ordered: matching [config settings](#combine-tokens-with-config-settings)
first, then the platform tokens (most specific first, such as `linux-x86_64`
before `linux`), then one token per flag, then extra tokens. A select takes the
first branch whose key comes earliest in that order, and `default` is the
fallback. `struo query schema <kind>` shows which attributes are configurable
and any extra tokens the ecosystem understands. Each ecosystem guide, such as
[Apple](/guide/graph/apple), describes its tokens and restrictions in a
"Choose values by configuration" section.

## Declare typed flags

The root manifest declares flags. Each has a type, a default, and for strings
an optional list of allowed values:

```toml
[flags.mode]
type = "string"
default = "fastbuild"
values = ["fastbuild", "dbg", "opt"]

[flags.lto]
type = "bool"
default = false
```

A root `struo.star` declares the same flags with `string_flag`, `bool_flag`,
and `int_flag`:

```python
string_flag(name = "mode", build_setting_default = "fastbuild", values = ["fastbuild", "dbg", "opt"])
bool_flag(name = "lto", build_setting_default = False)
```

Every flag contributes the token `<name>=<value>`, such as `mode=fastbuild` or
`lto=false`, so a select names it directly:

```python
copts = select({"mode=opt": ["-O2"], "default": []})
```

`--config mode=opt` sets the flag for one invocation. Struo checks the value
against the flag's type and allowed values and lists the valid choices when it
does not fit. Booleans accept `true`, `false`, `1`, and `0`. Passing a flag's
default reproduces the default configuration, outputs included. Flags are
workspace settings: a package manifest that declares one fails to load.

## Combine tokens with config settings

A config setting names a set of tokens that must all be active:

```python
config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])
```

which writes `[config_settings.linux_opt] match_all = ["linux", "mode=opt"]`.
When every token matches, the setting's name becomes a token ahead of all
others, so a `linux_opt` branch wins over `linux` and `mode=opt` branches in
the same select. An entry that looks like `<flag>=<value>` must name a declared
flag and one of its allowed values, or loading fails with a repair. Other
tokens, such as `linux` or `release`, are accepted as written.

## Name platforms

A platform names an operating system, an architecture, flag values, and extra
tokens:

```python
platform(name = "linux_arm", os = "linux", arch = "aarch64", tokens = ["musl"], flags = {"mode": "opt"})
```

`--config platform=linux_arm` applies all of them at once. Other `--config`
values apply after it, so `--config platform=linux_arm --config mode=dbg`
builds for `linux_arm` in debug mode. An unknown platform fails with the list
of declared ones.

A platform can extend one parent, as Bazel's `parents` does. `constraints`
maps a setting to the token that is active for it, so a child replaces only
the settings it names:

```python
platform(name = "base", os = "linux", arch = "x86_64", constraints = {"libc": "glibc", "board": "dev"})
platform(name = "musl", parents = ["base"], constraints = {"libc": "musl"})
```

`--config platform=musl` activates `linux`, `x86_64`, `musl`, and `dev`. The
child also replaces `os`, `arch`, and each flag it sets, and adds its
`tokens` to the parent's. Changing `base` changes `musl` too. A missing
parent, a cycle, or more than one parent fails with a repair.

## Build tools for the host

Tools that run during the build, such as a `genrule`'s `tools`, build for the
machine running Struo, not for the platform you pass. `--config
platform=musl` therefore builds the tool for the host while the outputs it
writes are for `musl`. Flags and `--config token=` values still apply to the
tools. A tool that a resolver generated, or that has no `select()` branch for
the host, builds for the configured platform instead.

## Limit where targets build

Any target can set `target_compatible_with`, a list of tokens that must all be
active:

```python
c_library(name = "epoll", srcs = ["epoll.c"], target_compatible_with = ["linux"])
```

It accepts `select`, and the token `incompatible` is never active, so a target
can also say where it does not build:

```python
target_compatible_with = select({"linux": [], "default": ["incompatible"]})
```

A target is incompatible when one of its tokens is inactive, or when it
depends, directly or transitively, on an incompatible target. When Struo
chooses the targets itself, it skips incompatible ones and names each with the
tokens it is missing: `struo test` and `struo build` without a target or with
`--all`, a `test_suite` or `alias` that stands for several targets, and
affected-test selection. Naming an incompatible target directly fails with an
`incompatible_target` diagnostic that lists the missing tokens and, when Struo
can tell, the `--config` values that would satisfy them.

`struo query targets` marks targets incompatible with the workspace
configuration with `incompatible`, which
holds the `unmet` tokens and, for an inherited incompatibility, the dependency
chain `through` which it comes. Validation still checks the visibility and
providers of incompatible targets, so the graph stays valid in every
configuration.

## Workspace-local compiler state

The root manifest can enable managed compiler state separately from build
selection tokens:

```toml
[local_execution_state]
enabled = true
max_size = "2GiB"
```

Choose a positive disk budget. The default remains stateless compilation.
The initial Rust subset covers non-LTO development workspace libraries and
binaries at any optimization level, with exclusions for tests and compiler
plugins.
Build-script directives contribute to state compatibility. Stateful results
and their dependents stay in the machine's local cache, where other checkouts
of the project reuse them, and target kinds that declare portable state can
seed empty state from an idle compatible checkout on the same machine; pure
dependencies keep normal shared caching. Unsupported executor or sandbox
combinations fail rather than silently changing that contract.

Read [Local incremental compilation](/guide/graph/rust#local-incremental-compilation)
for the complete subset and [Local execution state](/reference/manifest#local-execution-state)
for budget syntax.

## Next steps

- [Build Graph](/guide/graph/): declare targets and dependencies to
  configure.
- [Manifest reference](/reference/manifest): see every
  `[workspace.configuration]` field.
- [Apple](/guide/graph/apple): choose values for iOS, macOS, simulators, and
  devices.
