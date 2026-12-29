# `script_file`

The target that a script's path stands for. Struo creates it from the script's `# struo`
lines when a command, a [`script`](/reference/prelude/script), or another script's `needs`
line names the file. Do not declare it yourself.

```sh
struo query targets scripts/bundle.sh
struo build scripts/bundle.sh
```

[Scripts](/guide/scripted) explains how to write the lines, and
[how the lines apply in the graph](/reference/prelude/script#how-the-lines-apply-in-the-graph)
lists where a build treats them differently.

## Attributes

These are the values you see when you query the target. Each one comes from the script,
so change the script to change it.

| Attribute | Type | Comes from |
| --- | --- | --- |
| `path` | `string` | The script's path in the workspace |
| `runtime` | `string` | The program in the first line |
| `runtime_args` | `list<string>` | The arguments in the first line |
| `inputs`, `input_patterns` | `list<string>` | `input` lines, and the script itself |
| `outputs` | `list<string>` | `output` lines |
| `env` | `list<string>` | `env` lines |
| `cwd` | `string` | The `cwd` line |
| `fingerprints` | `list<string>` | `fingerprint` lines |
| `uses` | `list<string>` | `use` lines, in order |
| `tools` | `map<string, string>` | `tool` lines |
| `uncached` | `bool` | The `uncached` line |
| `remote` | `string` | The `remote` line |
| `output_symlinks` | `string` | The `output-symlinks` line |

## Dependencies

| Role | Comes from |
| --- | --- |
| `deps` | The scripts that `needs` lines name |
| `artifact_tools` | The targets that `tool` lines name |

## Verbs and outputs

`struo build` runs the script. Its `default` output group holds the declared outputs.
