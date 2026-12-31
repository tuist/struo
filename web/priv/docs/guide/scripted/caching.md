# Script Inputs and Outputs

Struo can't tell what a script does by looking at it. A script can read any file and
write anywhere, so before Struo can safely skip one, it needs two answers from you:

- **Inputs: when must the script run again?** Struo compares them with those of
  earlier runs. If nothing changed, the result would be the same, so the script
  doesn't need to run.
- **Outputs: what does the script leave behind?** Struo saves these files after a run
  and puts them back when it skips the script. A file you don't list isn't restored, so
  it would be missing on a computer that never ran the script.

The same answers let the script run on another computer: the inputs are the files to
send there, and the outputs are the files to bring back.

## Describe every relevant input

Use one `input` line per file, directory, or pattern:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/**/*.ts"
# struo input "../package-lock.json"
# struo output "../dist/"
# struo env "NODE_ENV"
# struo fingerprint "node --version"
# struo cwd ".."

npm run build
```

A directory covers every file inside it. Two more lines cover things that aren't
files:

- `env` passes an environment variable to the script and runs it again when the
  value changes. The script sees no other variables, except `PATH` and `HOME`.
- `fingerprint` runs a command and compares its output. Use it for the version
  of a tool the script calls. If the command fails, the script doesn't run.

::: tip Which inputs to list
List something if changing it can change what the script writes. If you leave it out,
Struo doesn't notice the change and restores an old result. If you list something that
has no effect on the result, such as a log file, the script runs again for nothing
each time it changes.
:::

If an input changes while the script runs, Struo keeps the result but doesn't cache it,
so the next run executes the script again. The same happens when the script writes to its
own inputs, even if the contents stay the same.

Struo doesn't notice a file that is added to an input directory or pattern while the
script runs.

## Connect dependent scripts

If another script produces an input, [connect the scripts](/guide/scripted/connecting)
with `needs`. Struo includes that script's outputs as inputs automatically.

## Let an agent check the script

Use the prompt in [Verification](/guide/scripted/verification) to find missing
inputs and check whether the same inputs produce the same outputs.

## Share results between computers

Two computers share a script's result when everything you listed is the same on both:
the inputs, the `env` variables, and what the `fingerprint` commands print.

`PATH` and `HOME` usually differ between people, so the script can use them, but Struo
doesn't compare them unless you ask. Two cases are worth a line:

- The result depends on the version of a tool the script calls. Add a `fingerprint` for
  that tool, such as `# struo fingerprint "node --version"`. Otherwise two computers
  with different versions share one result.
- The result contains the value of one of these variables, or the script reads files
  from the home directory. List the variable, such as `# struo env "HOME"`, and only
  computers with the same value share the result.

On Windows, a script you run directly always compares `HOME` when it is set.

[Use Struo in CI](/guide/ci) shows how to set up the shared cache itself.

## Run scripts in other languages

The interpreter reads and runs your script. For example, `python3` runs a
Python script. Put the interpreter after `struo exec --` in the first line:

::: code-group
```python [Python]
#!/usr/bin/env -S struo exec -- python3
# struo input "../src/**/*.py"
# struo output "../dist/"

print("build")
```

```js [Node.js]
#!/usr/bin/env -S struo exec -- node
// struo input "../src/**/*.js"
// struo output "../dist/"

console.log("build");
```

```ruby [Ruby]
#!/usr/bin/env -S struo exec -- ruby
# struo input "../lib/**/*.rb"
# struo output "../dist/"

puts "build"
```

```elixir [Elixir]
#!/usr/bin/env -S struo exec -- elixir
# struo input "../lib/**/*.ex"
# struo output "../dist/"

IO.puts("build")
```
:::

Struo reads the lines after `#`, `//`, `;`, `--`, `%`, or `'`, whichever your
language uses for comments.

To leave a script's first line as it is, name the interpreter when you call it:

```sh
struo exec -- python3 scripts/build.py
```

## Run a script every time

Add `# struo uncached` to a script that must always run, such as one that talks
to a server. Scripts it `needs` are still cached.

## Choose how symbolic links are stored

A symbolic link points to another file or directory. Some output directories,
such as `node_modules/`, contain links to files outside them.
Struo saves a copy of those files, so the directory
works wherever it is restored. To save the links themselves, add:

```sh
# struo output "../dist/"
# struo output-symlinks "preserve"
```

Do this only when the files they point to will exist on the computer that
restores them.

## Supported headers

| Header | Purpose |
| --- | --- |
| `input` | A file, directory, or pattern the script reads. |
| `output` | A file or directory to save and restore. |
| `cwd` | The directory the script runs in. |
| `env` | An environment variable to pass in and compare. Not for [secrets](/guide/security/secrets). |
| `fingerprint` | A command whose output is compared, such as a version check. |
| `needs` | [Another script to run first](/guide/scripted/connecting). Its outputs become inputs. |
| `use` | [Node.js or an npm command](/guide/scripted/dependencies#run-an-npm-command) to run by name. |
| `tool` | A [target whose directory the script uses](/guide/scripted/dependencies#use-a-github-release). |
| `uncached` | Run the script every time. Takes no value. |
| `remote` | The [infrastructure provider](/guide/infrastructure/remote-execution) to run the script on. |
| `output-symlinks` | `materialize-external` (the default) copies linked files. `preserve` keeps the links. |

`input`, `output`, `env`, `fingerprint`, `needs`, `use`, and `tool` can appear more than
once.

## Next steps

- [Dependencies](/guide/scripted/dependencies): use tools that Struo downloads.
- [Remote Execution](/guide/infrastructure/remote-execution): run a script on
  another computer.
