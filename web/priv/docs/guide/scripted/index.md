# Scripts

You don't have to rerun a slow script to get back a file it created. Tell Struo what the script reads and writes so it can save the result and restore it when the inputs match.

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"

LC_ALL=C sort names.txt > sorted.txt
```

Save this as `sort.sh` beside `names.txt` and run `struo exec -- sh sort.sh`.
Delete `sorted.txt` and run the same command again. Struo restores the file from the cache.
Edit `names.txt` and the script runs again. You can try this with one script,
without setting up the rest of your project.

::: cards
- file_text [Cache a script](/reference/prelude/script): Ask your agent to find a script worth caching and show when it runs again.

  Find one script that produces files from local inputs and is safe both to repeat and to skip. If none qualifies, explain why and stop. In a disposable copy, add headers from https://struo.run/docs-markdown/reference/prelude/script_file without changing the script's behavior. Use https://struo.run/docs-markdown/reference/checks to check the declarations. Compare the original output with the cached copy after deleting and restoring it, then change an input and show that the result updates. Show me the diff and any dependencies you couldn't verify.
:::

<!-- reference -->

Choose which work to reuse:

- **Caching** skips the script when nothing it reads has changed.
- **Remote caching** shares its result, so a teammate or a CI job can download it
  instead of running the script again.
- **Remote execution** runs it on another computer, which helps when it is too heavy for
  yours.

Caching works on your computer right away, in any language. You don't need
Struo's project file, `struo.star`. An infrastructure provider supplies the
shared cache or the computers that run your scripts. You can
[add them](#add-remote-caching-and-execution) once the script is cached.

Good scripts to start with are slow ones that turn files into other files, such as
generating code, packaging, or preparing test data. Don't cache a script whose purpose
is to change something elsewhere, such as deploying, because Struo would skip it on the
next run.

## Cache a script you already have

Say you have a `scripts/build.sh` that builds your project's frontend with npm.
Change its first line so that Struo runs it. Add the `# struo` comments below.
These comments at the top of a script are called **headers**.

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/"
# struo input "../package.json"
# struo input "../package-lock.json"
# struo output "../dist/"
# struo fingerprint "node --version"
# struo cwd ".."

npm run build
```

Run it:

```sh
./scripts/build.sh
```

This first run builds the project and ends with `cache miss`. Now run the same script
again without changing anything:

```sh
./scripts/build.sh
```

This time it ends with `cache hit`. Struo skipped the build and restored `dist/` from
the cache.

The lines at the top tell Struo what matters to the result:

- `input` names a file, directory, or pattern that the script reads.
- `output` names what to save and restore.
- `fingerprint` runs a short command and compares what it prints, so a new
  Node.js version builds again.
- `cwd` sets the directory the script runs in.

Paths start from the script's own directory. The script file itself is always an
input.

Everything else about the script stays the same. You can still call it from a
`Makefile`, an npm script, or CI.

## See the script as a graph

Struo represents work and its dependencies as a [graph](/guide/concepts#graph).
One script makes the smallest possible graph. The script is the
[target](/guide/concepts#target) you ask Struo to build, and running it is the
only [action](/guide/concepts#action) Struo needs to perform.

Inspect the graph without running the script:

```sh
struo query targets scripts/build.sh
```

```text
targets:
  scripts/build.sh (script_file) [build, affected-inputs]
    inputs: package-lock.json, package.json, scripts/build.sh, src/**/*
    outputs: dist
    tool bash: bash
```

The target's name is the script's path. If it
[needs other scripts](/guide/scripted/connecting), they are in the
list too, each as its own target.

Compare the inputs and outputs with what the script really uses. A misspelled name
after `struo` stops the query and shows the one you probably meant. A line that doesn't
start with `# struo` is an ordinary comment, so whatever it names is missing here.

## Add remote caching and execution

So far, your computer does all the work, and only you benefit from the cache. A heavy
script still slows down everything else you are doing, and your teammates and CI
run it again for the same result.

You can share the result, run the script on another computer, or both. Either one
needs an [infrastructure provider](/guide/infrastructure/), which you describe in a
`struo.star` file.

**Remote caching** means a result is computed once and reused by everyone. Once you
select a provider for the shared cache, Struo also saves the script's result there, and
a teammate or a CI job downloads it instead of running the script. The script stays as
it is. [Share results between computers](/guide/scripted/caching#share-results-between-computers)
explains when two computers can use the same result.

**Remote execution** keeps your computer free while the script runs, and lets the script
use a machine with more processors or memory than yours. If your provider offers it,
name the provider in one more line, here one called `workers`:

```sh
# struo remote "workers"
```

You still start the script the same way. The other computer has its own tools and
receives only the files you listed as `input`, so a file you forgot to list is
missing there. [Remote Execution](/guide/infrastructure/remote-execution)
has a full example.

## Connect the script to other targets

When another script or target uses what your script writes, you can
[connect them in a graph](/guide/scripted/connecting). Struo works out which
scripts need to run and in what order.

## Next steps

- [Inputs and Outputs](/guide/scripted/caching): decide when to run the script again and what to restore.
- [Script Tools](/guide/scripted/dependencies): declare the command-line tools the script calls.
- [Connecting Scripts](/guide/scripted/connecting): use one script's output in another.
- [Verification](/guide/scripted/verification): check that the script produces results you can reuse.
