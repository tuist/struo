# Script Inputs and Outputs

Tell Struo exactly what a script depends on, so it runs when it should and is
skipped when it can be. Start with the files, then add only what else can change
the result.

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
  value changes. Struo hides every variable you don't list, except `PATH` and
  `HOME`.
- `fingerprint` runs a command and compares its output. Use it for the version
  of a tool the script calls. If the command fails, the script doesn't run.

::: tip List what matters, and no more
A missing input restores an old result. An unneeded one, such as a log file,
makes the script run every time.
:::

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

Struo runs `generate-assets.sh`, or restores it from the cache, and treats its
outputs as inputs of this script. You don't list them again. If the first script
runs but writes the same files as before, this one is still a cache hit. Scripts
that don't depend on each other run at the same time.

## Share results between computers

Two computers share a script's result only when everything Struo compares is the
same on both. Two values often differ:

- **`PATH`** decides which programs a script finds, so it is part of the
  comparison. Set the same value everywhere, for example
  `struo exec -e PATH=/usr/bin:/bin -- bash scripts/build.sh`. Then add a
  `fingerprint` for each tool whose version matters. A script that runs with an
  interpreter from your `mise.toml`, such as `node` or `python`, doesn't need
  this, because Struo gives it the same `PATH` everywhere. A shell script does.
- **`HOME`** isn't compared on Linux and macOS. If your output contains the home
  directory's path, or the script reads files from it, add
  `# struo env "HOME"`. Otherwise people with different files there would share
  one result. On Windows, `HOME` is always compared.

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

## Use a mise file task

A [mise file task](https://mise.jdx.dev/tasks/file-tasks.html) can carry the same
lines, and people keep running it with `mise run`:

```sh
#!/usr/bin/env -S struo exec -- bash
#MISE description="Build assets"
# struo input "../src/**/*.ts"
# struo output "../dist/"

npm run build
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
| `tool` | A [target whose files the script uses](/guide/scripted/tools). |
| `uncached` | Run the script every time. Takes no value. |
| `remote` | The [infrastructure provider](/guide/infrastructure/remote-execution) to run the script on. |
| `output-symlinks` | `materialize-external` (the default) copies linked files. `preserve` keeps the links. |

`input`, `output`, `env`, `fingerprint`, `needs`, and `tool` can appear more than
once.

## Next steps

- [Check a Script](/guide/scripted/checks): find an input you forgot before you
  share results.
- [Use a Pinned Tool](/guide/scripted/tools): run a tool that Struo downloads or
  builds.
- [Remote Execution](/guide/infrastructure/remote-execution): run a script on
  another computer.
