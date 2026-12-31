# Typed flags, condition sets, platforms, and target compatibility

Status: accepted; implemented

A configuration in Struo is an operating system, an architecture, and an
ordered list of tokens. `select()` picks the first branch whose key is an
active token, then `default`. That covers Bazel's most common `select()` use,
but Bazel users also declare typed build settings, combine conditions with
`config_setting`, name platforms, and mark targets that only build on some of
them. This RFC adds those four things on top of tokens, so every new concept
lowers to the token model that `select()`, configuration identity, and output
scoping already use.

## Typed flags become tokens

The root manifest declares flags. Each one has a type, a default, and for
strings an optional list of allowed values:

```starlark
string_flag(
    name = "mode",
    default = "fastbuild",
    values = ["fastbuild", "dbg", "opt"],
)

bool_flag(name = "lto", default = False)
```

In a root `struo.star` the same tables come from `string_flag`, `bool_flag`,
and `int_flag`, as in Bazel's Skylib:

```python
string_flag(name = "mode", build_setting_default = "fastbuild", values = ["fastbuild", "dbg", "opt"])
bool_flag(name = "lto", build_setting_default = False)
```

`--config mode=opt` sets a flag for one invocation. Struo checks the value
against the type and allowed values and fails with the valid choices when it
does not fit. Every flag contributes one token, `<name>=<value>`, such as
`mode=opt` or `lto=false`, so a select branch names it directly:
`select({"mode=opt": ["-O2"], "default": []})`. Flag tokens follow the
platform tokens and precede extra tokens, in flag name order. Flags only exist
at the root, like `[workspace.configuration]`; package manifests that declare
them are rejected, and so are flags named `os`, `arch`, `token`, or `platform`.
Flag, setting, and platform names use letters, digits, `_`, `-`, and `.`.

Booleans accept `true`, `false`, `1`, and `0` and are stored as `true` or
`false`; integers are stored in canonical decimal form. An unknown `--config`
key fails with an `unknown_configuration_key` diagnostic listing `os`, `arch`,
`token`, `platform`, and every declared flag; a value that does not fit fails
with `invalid_flag_value` and the allowed choices.

Because flag values become tokens, they take part in configuration identity
through the existing canonical encoding, and only the resulting values matter,
not the flags that set them: passing a flag's default reproduces the default
configuration digest and output paths.

## Condition sets combine tokens

A `config_setting` names a conjunction of tokens:

```python
config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])
```

which writes `[config_settings.linux_opt] match_all = [...]`. When every token
in `match_all` is active, the setting's name becomes an active token placed
before all others, so it wins over the tokens it combines, matching Bazel's
rule that the most specialized condition wins. When several settings match,
the one with more `match_all` tokens comes first, and a setting may name
another setting. A `match_all` entry shaped like `<flag>=<value>` that names an
undeclared flag, or a value outside a string flag's `values`, fails loading
with a repair listing the declared flags or allowed values. Other entries, such
as `linux` or `release`, cannot be checked against anything and are accepted.
An empty `match_all` is rejected.

## Platforms are named configurations

A platform names an operating system, an architecture, flag values, and extra
tokens:

```python
platform(name = "linux_arm", os = "linux", arch = "aarch64", tokens = ["musl"], flags = {"mode": "opt"})
```

which writes `[platforms.linux_arm]`. Its flag values are checked against the
declared flags when the workspace loads.

`--config platform=linux_arm` applies all of them at once, before other
`--config` overrides, which can still refine it. This is the Struo equivalent
of Bazel's `--platforms`. An unknown platform fails with `unknown_platform` and
the declared names. Platforms are not constraint graphs: there is no
`constraint_setting` hierarchy, and a platform cannot inherit from another.

## Targets declare where they are compatible

Every target may set `target_compatible_with`, a list of tokens that must all
be active:

```python
c_library(name = "epoll", srcs = ["epoll.c"], target_compatible_with = ["linux"])
```

It accepts `select()`, so the Bazel idiom
`select({"linux": [], "default": ["incompatible"]})` also works: `incompatible`
is a token that is never active. A target is incompatible when one of its
tokens is inactive, or when one of its dependencies is incompatible.

Compatibility is computed when the graph loads: each target records the
`target_compatible_with` tokens its configuration leaves inactive, and a
shared graph helper derives transitive incompatibility, keeping the unmet
tokens of the root cause and the dependency chain to it.

Incompatible targets are skipped, not failed, when Struo chose them: `struo
test` without a target, `struo build` and `struo lint` without a target or with
`--all`, a `test_suite` or `alias` that stands for several targets, and
affected-test selection (`struo test --changed-path`, `struo query
affected-tests`, `struo query test-plan`). Each skip is reported on stderr with
the unmet tokens. Naming one directly on the command line (build, lint, run,
test, a test unit, or a test plan for that target) fails with an
`incompatible_target` diagnostic that lists the unmet tokens and, when Struo
can find one, the `--config` values that satisfy them: the `os`, `arch`, flag,
and `token` values the tokens name, or a declared platform that activates every
token when that is shorter. No suggestion is offered for `incompatible`. Dependency validation still
checks visibility and providers for incompatible targets, so a graph stays
valid on every platform.

`struo query targets` and the `struo_query_targets` MCP tool report
`"incompatible": {"unmet": [...], "through": [...]}` for each incompatible
target, against the workspace configuration.

The field is generic. It lives beside `visibility` in the shared target
schema, `struo edit` operations accept it, and no target kind participates.

## What stays out

Transitions, aspects, and toolchain resolution through constraints remain out
of scope. So do registered execution platforms: a target names the machine its
commands need with `exec_properties`, which Tuist and REAPI providers match and
others refuse, and its configuration does not follow. Trigger invocations still
carry an explicit `os`, `arch`, and token list and do not apply the workspace's flag defaults or
config settings. `struo query targets` reports compatibility for the workspace
configuration only; it takes no `--config`. Tools that genrules and other kinds run still
build in the target configuration.
