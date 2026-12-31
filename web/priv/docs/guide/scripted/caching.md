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

Use `needs` when another script must run first:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo needs "./generate-assets.sh"
# struo input "../src/**/*.ts"
# struo output "../dist/"
# struo cwd ".."

npm run build
```

The two scripts are now a [graph](/guide/concepts#graph) with two targets. Each has one
action, which runs its script, and `build.sh` depends on `generate-assets.sh`:

```sh
struo query targets scripts/build.sh
```

```text
targets:
  scripts/build.sh (script_file) [build, affected-inputs]
    inputs: scripts/build.sh, src/**/*.ts
    outputs: dist
    needs: scripts/generate-assets.sh
    tool bash: bash
  scripts/generate-assets.sh (script_file) [build, affected-inputs]
    inputs: scripts/generate-assets.sh, assets/**/*
    outputs: src/assets.ts
    tool bash: bash
```

Struo runs `generate-assets.sh` first, or restores it from the cache, and treats its
outputs as inputs of `build.sh`, so you don't list them again. If the first script runs
but writes the same files as before, the second is still a cache hit. Scripts that don't
depend on each other run at the same time.

## Let an agent check the script

A forgotten input is easy to miss, because the script still works. It only shows later,
when Struo restores an old result. Finding one means running the script in a few
different ways and correcting its lines, which a coding agent can do for you:

::: cards
- checkup_list [Check a script](/reference/checks): Find inputs the script forgot, and output that changes from run to run.

  Check that a script in this project declares everything its result depends on, and correct its `# struo` lines.

  First ask me which script. These checks run it several times, so if it deploys, sends, or changes something outside this project, stop and tell me instead.

  Read https://struo.run/docs-markdown/guide/scripted/caching for the lines and https://struo.run/docs-markdown/reference/checks for the commands.

  Run the script with `struo exec --sandbox inputs -- <interpreter> <script>`, and declare any project file it can't find. Then read the script for what that check can't see: environment variables, tool versions, files outside the project, and downloads. Declare those that can change the result.

  Run `struo exec --verify-reproducible --script -- <interpreter> <script>` to compare two fresh runs. If the outputs differ, tell me why. Ask before you change what the script does.

  Finish by running the script normally twice, and show me that the second run is a cache hit. List the lines you changed and why, and anything you couldn't check.
:::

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

## Use another script runtime

Put the interpreter after `struo exec --` in the first line:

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

Some output directories, such as `node_modules/`, contain links to files
elsewhere on your computer. Struo saves a copy of those files, so the directory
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
| `needs` | Another script to run first. Its outputs become inputs. |
| `use` | A [program to run by name](/guide/scripted/dependencies#run-an-npm-command). |
| `tool` | A [target whose directory the script uses](/guide/scripted/dependencies#declare-a-program). |
| `uncached` | Run the script every time. Takes no value. |
| `remote` | The [infrastructure provider](/guide/infrastructure/remote-execution) to run the script on. |
| `output-symlinks` | `materialize-external` (the default) copies linked files. `preserve` keeps the links. |

`input`, `output`, `env`, `fingerprint`, `needs`, `use`, and `tool` can appear more than
once.

## Next steps

- [Dependencies](/guide/scripted/dependencies): use programs that Struo downloads.
- [Remote Execution](/guide/infrastructure/remote-execution): run a script on
  another computer.
