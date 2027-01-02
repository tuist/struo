# Configurations

Keep development and release builds side by side without copying your build settings. In `struo.star`, describe what changes between them, such as compiler options. Choose a configuration for one build without changing the project defaults.

Everything on this page goes in `struo.star`. Defaults, flags, config settings, and
platforms are calls of their own, and the rest are arguments of a target.

## Declare workspace defaults

`workspace` sets the configuration every invocation starts from:

```starlark
workspace(
    configuration = {"os": "linux", "arch": "arm64", "tokens": ["release"]},
)
```

A **token** is a word that stands for one fact about the configuration, such as
`linux`, `arm64`, or `release`. Struo adds tokens for the operating system and
architecture, and you add your own in `tokens`. See the full list with:

```sh
struo query workspace
```

The [manifest reference](/reference/manifest) describes the fields and the names
Struo treats as the same, such as `arm64` and `aarch64`.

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
of valid keys.

Building the same target under two configurations from one checkout keeps
both results:

```sh
struo build apps/Support                         # default configuration
struo build apps/Support --config token=release  # separate outputs
```

The first writes to `.struo/out/apps/Support/`. The second writes to a directory inside
it, whose name starts with `cfg-`. Each build prints the paths of its outputs.

## Choose values with select

Configurable attributes, sources, and dependencies use `select` to vary by
token. A target can choose its dependencies for the configured platform:

```starlark
deps = select({
    "macos": ["./apple_support"],
    "linux": ["./linux_support"],
    "default": ["./portable_support"],
}),
```

Sources can do the same:

```starlark
srcs = select({"linux": ["epoll.c"], "default": ["poll.c"]}),
```

So can any other configurable attribute:

```starlark
sdk_frameworks = select({"ios": ["UIKit"], "macos": ["AppKit"]}),
```

To add values that depend on different tokens, join the parts with `+`. Each part
is a list or a select of lists. Strings work the same way:

```starlark
copts = ["-Wall"]
    + select({"release": ["-O2"], "default": ["-O0"]})
    + select({"linux": ["-fPIC"], "default": []}),
```

When several branches match, Struo takes the first one in this order:

1. a matching [config setting](#combine-tokens-with-config-settings);
2. the platform, the most specific name first, so `linux-x86_64` wins over `linux`;
3. the value of a flag;
4. a token you added with `tokens` or `--config token=`;
5. `default`. `struo query schema <kind>` shows which attributes are configurable
and any extra tokens the ecosystem understands. Each ecosystem's page, such as
[Apple](/guide/graph/apple), describes its tokens and restrictions in a
"Choose values by configuration" section.

## Declare typed flags

`string_flag`, `bool_flag`, and `int_flag` declare flags. Each has a default, and a
string flag can list its allowed values:

```starlark
string_flag(
    name = "mode",
    values = ["fastbuild", "dbg", "opt"],
    build_setting_default = "fastbuild",
)

bool_flag(name = "lto", build_setting_default = False)
```

Every flag contributes the token `<name>=<value>`, such as `mode=fastbuild` or
`lto=false`, so a target's select names it directly:

```starlark
copts = select({"mode=opt": ["-O2"], "default": []}),
```

`--config mode=opt` sets the flag for one invocation. Struo checks the value
against the flag's type and allowed values and lists the valid choices when it
does not fit. Booleans accept `true`, `false`, `1`, and `0`. Passing a flag's
default reproduces the default configuration, outputs included. Flags are
workspace settings, so you declare them outside `directory(...)`.

## Combine tokens with config settings

A config setting names a set of tokens that must all be active:

```starlark
config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])
```

When every token matches, the setting's name becomes a token ahead of all
others, so a `linux_opt` branch wins over `linux` and `mode=opt` branches in
the same select. An entry that looks like `<flag>=<value>` must name a declared
flag and one of its allowed values, or loading fails with a repair. Other
tokens, such as `linux` or `release`, are accepted as written.

## Name platforms

A platform names an operating system, an architecture, flag values, and extra
tokens:

```starlark
platform(
    name = "linux_arm",
    os = "linux",
    arch = "aarch64",
    tokens = ["musl"],
    flags = {"mode": "opt"},
)
```

`--config platform=linux_arm` applies all of them at once. In a `select`, match one of
those values, such as `linux` or `mode=opt`, because the platform's own name isn't a branch. Other `--config`
values apply after it, so `--config platform=linux_arm --config mode=dbg`
builds for `linux_arm` in debug mode. An unknown platform fails with the list
of declared ones.

A platform can extend one parent, as Bazel's `parents` does. `constraints`
maps a setting to the token that is active for it, so a child replaces only
the settings it names:

```starlark
platform(
    name = "base",
    os = "linux",
    arch = "x86_64",
    constraints = {"libc": "glibc", "board": "dev"},
)

platform(
    name = "musl",
    parents = ["base"],
    constraints = {"libc": "musl"},
)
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
tools. A tool whose dependencies Struo read from a native project, or that has no
`select` branch for the host, builds for the configured platform instead.

## Limit where targets build

Any target can set `target_compatible_with`, a list of tokens that must all be
active:

```starlark
c_library(
    name = "epoll",
    srcs = ["epoll.c"],
    target_compatible_with = ["linux"],
)
```

It accepts `select`, and the token `incompatible` is never active, so a target
can also say where it does not build:

```starlark
target_compatible_with = select({"linux": [], "default": ["incompatible"]}),
```

A target is incompatible when one of its tokens is inactive, or when it
depends, directly or transitively, on an incompatible target. When Struo
chooses the targets itself, it skips incompatible ones and names each with the
tokens it is missing: `struo test` and `struo build` without a target or with
`--all`, a `test_suite` or `alias` that stands for several targets, and
affected-test selection. If you name an incompatible target yourself, the command
fails. The error lists the missing tokens and, when Struo can tell, the
`--config` values that would satisfy them.

`struo query targets` marks the targets that don't fit the workspace
configuration, and says which token or dependency is the reason:

```text
targets:
  m (genrule) [build]
    incompatible: target_compatible_with needs inactive `macos`
  n (genrule) [build]
    incompatible: depends on incompatible `m`, whose target_compatible_with needs inactive `macos`
```

Struo still checks who may use an incompatible target and whether its dependencies
provide what it needs, so those mistakes show up on every platform.

## Read next

- [Graph](/guide/graph/): declare targets and dependencies to
  configure.
- [Manifest reference](/reference/manifest): see every
  `workspace(configuration = ...)` field.
- [Apple](/guide/graph/apple): choose values for iOS, macOS, simulators, and
  devices.
