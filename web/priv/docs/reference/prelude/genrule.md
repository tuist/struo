# `genrule`

Generate files with a shell command.

## Description

Set `cmd` or `cmd_bash` to a command to run from the workspace root. The command reads the files in
`srcs` and must write every file in `outs`. Targets that accept targets in
`srcs`, such as `c_library` and `filegroup`, receive the `outs` when they name
the genrule there.

`cmd_bash` takes precedence over `cmd` and always uses Bash. For `cmd`, Struo
uses `shell` if set, otherwise `bash` on PATH, then `sh`. PATH for
the command holds the shell's directory and the system directories; add more
with `env`. Changing `cmd`, a source, or a tool rebuilds the outputs and the
targets that use them.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `outs` | list&lt;string&gt; | yes | | Files the command writes, relative to the target's output directory |
| `cmd` | string | Unless `cmd_bash` is set | | Command to run, with the substitutions below |
| `cmd_bash` | string | Unless `cmd` is set | | Bash command with the same substitutions |
| `executable` | bool | no | `False` | Make the single output runnable |
| `tools` | list&lt;string&gt; | no | `[]` | Targets the command runs, such as a binary built in the workspace. They build for the host, not the configured platform |
| `shell` | string | no | `bash`, then `sh`, on PATH | Shell that runs `cmd` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the command |

`outs`, `tools`, `executable`, and `shell` are not configurable; `cmd`, `cmd_bash`, and `env` accept
`select()`.

## Substitutions

| Form | Expands to |
| --- | --- |
| `$(location x)`, `$(execpath x)`, `$(rootpath x)` | The path of `x`: a file in `srcs` or `outs`, or a target in `srcs` or `tools` with exactly one file |
| `$(locations x)`, `$(execpaths x)`, `$(rootpaths x)` | Every file of `x`, separated by spaces |
| `$<` | The only source; fails when `srcs` has more than one file |
| `$@` | The only output; fails when `outs` has more than one file |
| `$(SRCS)`, `$(OUTS)` | Every source, every output |
| `$(RULEDIR)` | The target's output directory |
| `$(@D)` | The output's directory with one output, otherwise the target's output directory |
| `$$` | A literal `$`, as in `$$HOME` or `$$(date)` |

`x` is written as in `srcs`: `./name` or `name` for a file or target in the
package, `../other/name` or a workspace path for another package. Any other
`$` form fails analysis and names the supported ones. For a tool, `x` expands
to the path of its executable.

Paths are substituted without quoting, as in Bazel. A source, output, or tool
path that contains a space or a character the shell interprets, such as `;`
or `$`, fails analysis with `genrule_unsafe_path` instead of reaching the
shell.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `srcs` | `files` | Targets named in `srcs` whose files the command reads |
| `tools` | any target | Targets named in `tools`, built for the host before the command runs |

## Providers and capabilities

The target emits `files`, the paths of its `outs` in order, and exposes
`build` with the `default` output group. With `executable = True`, it also
emits `struo_executable` and exposes `run`. List exactly one file in `outs`.

## Example

```toml
[[target]]
name = "config_header"
kind = "genrule"
srcs = ["config.h.in"]

[target.attrs]
outs = ["config.h"]
cmd = "sed 's/@ANSWER@/42/' $< > $@"
```

The same target in `struo.star`:

```python
genrule(
    name = "config_header",
    srcs = ["config.h.in"],
    outs = ["config.h"],
    cmd = "sed 's/@ANSWER@/42/' $< > $@",
)
```

## Generate a tool

This example writes a script, then runs it from a second rule. Struo sets the
execute permission, so the command only needs to write the file.

```python
genrule(
    name = "greet",
    outs = ["greet.sh"],
    cmd_bash = "printf '#!/bin/sh\\necho hello world\\n' > $@",
    executable = True,
)

genrule(
    name = "message",
    tools = ["./greet"],
    outs = ["message.txt"],
    cmd = "$(location ./greet) > $@",
)
```

With these targets in the root `struo.star`, `struo run greet` runs the
script directly. `struo build message` writes `hello world` to `message.txt`.

## Differences from Bazel

Tools build for the host, as in Bazel's exec configuration, and keep the
invocation's flags and `--config token=` values. A tool that a resolver
generated builds for the configured platform. `cmd_ps`, `stamp`, and Make
variables other than those above are not supported.
