# `script`

A `script` gives a script a target name, so that you can build it by that name and other targets
can read what it writes. The script's `# struo` lines declare everything else.
[Scripts](/guide/scripted) explains how to write them.

## Example

```starlark
script(
    name = "bundle",
    path = "scripts/bundle.sh",
)

genrule(
    name = "summary",
    srcs = ["./bundle"],
    cmd = "wc -l < $< > $@",
    outs = ["lines.txt"],
)
```

`summary` counts the lines of the file that `scripts/bundle.sh` writes.

Print the complete starter, with its source files:

```sh
struo query example script script-minimal
```

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `path` | string | yes | The script to name |

`path` starts at the root of the project. Begin it with `./` to start at the directory the
target is declared in. The file itself must begin with `#!`.

## Providers and verbs

The target emits `files` and `script_action`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

`struo build` runs the script. Its `default` output group holds the declared outputs, and
targets that accept targets in `srcs` receive them.

## The target behind the name

Every script is a target of kind [`script_file`](/reference/prelude/script_file), named by its
path. Struo creates it when a command, a `script`, or another script's `needs` line names the
file, so you never declare one. `script` stands for that target. Several names for one script,
or several scripts that need it, run it once.

```sh
struo query targets scripts/bundle.sh
struo build scripts/bundle.sh
struo build bundle
```

If a target of the project has the same name as the file, the name means that target.

## How the lines apply in the graph

| Line | In `struo build` |
| --- | --- |
| `input`, `output`, `env`, `cwd` | As when the script runs itself |
| `needs` | Builds the other script and reads its outputs |
| `use` | Prepares a [private search path](/reference/prelude/script_environment) for the script |
| `tool` | Builds the target and uses the [closed environment](/guide/scripted/dependencies#write-the-script-for-a-closed-environment) |
| `fingerprint` | The command runs while Struo prepares the build |
| `uncached` | The script runs in every build |
| `remote` | Fails unless you pass `--remote` |
| `output-symlinks` | Fails. Run the script itself |

`--remote` runs the whole build with the provider you select, not only this script.

The script writes its outputs to the paths it declares, not to the target's own output
directory. A run of the script itself and a build of the target save separate results.
