# `script_file`

A `script_file` is the target that a script's path stands for. Struo creates it from the
script's `# struo` lines when a command, a [`script`](/reference/prelude/script), or another
script's `needs` line names the file. Do not declare it yourself.

```sh
struo query targets scripts/bundle.sh
struo build scripts/bundle.sh
```

[Scripts](/guide/scripted) shows how to cache a script. When you use `struo build` instead of
[`struo exec`](/reference/cli/exec), check
[which headers work differently](/reference/prelude/script#how-the-lines-apply-in-the-graph).

Print a starter with a script:

```sh
struo query example script_file script-minimal
```

## Attributes

These are the values you see when you query the target. Each one comes from the script, so
change the script to change it.

| Attribute | Type | Comes from |
| --- | --- | --- |
| `path` | string | The script's path in the workspace |
| `runtime` | string | The program in the first line |
| `runtime_args` | list&lt;string&gt; | The arguments in the first line |
| `inputs`, `input_patterns` | list&lt;string&gt; | `input` lines, and the script itself |
| `outputs` | list&lt;string&gt; | `output` lines |
| `env` | list&lt;string&gt; | `env` lines |
| `cwd` | string | The `cwd` line |
| `fingerprints` | list&lt;string&gt; | `fingerprint` lines |
| `uses` | list&lt;string&gt; | `use` lines, in order |
| `tools` | map&lt;string, string&gt; | `tool` lines |
| `uncached` | bool | The `uncached` line |
| `remote` | string | The `remote` line |
| `output_symlinks` | string | The `output-symlinks` line |

## Dependency Edges

| Edge | Comes from |
| --- | --- |
| `deps` | The scripts that `needs` lines name |
| `artifact_tools` | The targets that `tool` lines name |

## Providers and verbs

The target emits `files` and `script_action`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
| `affected-inputs` | none |

`struo query affected-tests` uses `affected-inputs` to find the files the target reads besides
`srcs`.

`struo build` runs the script. Its `default` output group holds the declared outputs.

## Choose the interpreter

The first line of the script starts with `#!` and names the interpreter that runs it. Use that
exact name in `struo exec`, including any directory:

- For `#!/bin/sh`, run `struo exec -- /bin/sh scripts/bundle.sh`.
- For `#!/usr/bin/env sh`, run `struo exec -- sh scripts/bundle.sh`.

Struo treats `/bin/sh` and `sh` as different names even if both start the same shell.

## Script headers

Put headers in the comments before the first line of code. Use the script's comment prefix (`#`,
`//`, `;`, `--`, `%` or `'`), then `struo` and a header name. Each header except `uncached`
takes one double-quoted value. Put each value on its own line. File paths in `input` and
`output` start at the script's directory, even when `cwd` changes where the script runs.

You can repeat these headers:

- `# struo input "src/"` compares a file, directory or pattern before reusing a result.
- `# struo output "dist/"` saves and restores a file or directory.
- `# struo env "NODE_ENV"` passes the variable and compares its value. Never use this for
  [secrets](/guide/security/secrets).
- `# struo fingerprint "node --version"` compares the command's output. A failed command stops
  the run.
- `# struo needs "./sort.sh"` runs [another script](/guide/scripted/connecting) first and uses
  its outputs as inputs.
- `# struo use "node@22.24.0"` puts
  [Node.js or npm commands](/reference/prelude/script_environment) on the script's search path.
- `# struo tool "tools/jq"` makes a target's output directory available as `$JQ_ROOT`.

Use each of these at most once:

- `# struo cwd ".."` runs the script in the parent of its directory.
- `# struo uncached` runs the script every time. Its dependencies can still use the cache.
- `# struo remote "workers"` runs the script on the named
  [execution provider](/guide/infrastructure/remote-execution).
- `# struo output-symlinks "preserve"` keeps symbolic links. The default,
  `materialize-external`, copies files linked from outside the output.

## Tool lookup

With `use` or `tool`, start the script with `sh` or `bash`. The script can't look up ordinary
host commands on `PATH`. Shell builtins still work. Linux requires Bubblewrap. See
[Script Dependencies](/guide/scripted/dependencies) for examples.

For `use`, declare one [supported Node.js version](/reference/prelude/script_environment) and
optionally one `# struo use "npm:NAME"` per direct dependency in the root `package-lock.json`.
Call the commands by name. Don't combine `use` with `fingerprint` or `env "PATH"`.

For `tool`, choose a target that provides a directory. Struo uppercases the last part of the
target name, replaces dots and hyphens with underscores and appends `_ROOT`. To avoid a
collision, name the variable explicitly, as in `# struo tool "OTHER_ROOT=other/jq"`.
