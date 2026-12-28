# Scripts

If your project already has scripts, they are the first piece of it you can optimize.
You don't have to rewrite them or describe the rest of your project to Struo.

Add a few comment lines that say what a script reads and writes. They turn the script
into the smallest [graph](/guide/concepts#graph) there is: one
[target](/guide/concepts#target) whose only [action](/guide/concepts#action) runs the
script. You can then bring in one improvement at a time:

- **Caching** skips the script when nothing it reads has changed.
- **Remote caching** shares its result, so a teammate or a CI job can download it
  instead of running the script again.
- **Remote execution** runs it on another computer, which helps when it is too heavy for
  yours.

Caching works on your computer right away, with any language and without a
`struo.star`. The remote parts need an infrastructure provider, and you can
[add them](#add-remote-caching-and-execution) once the script is cached.

Good scripts to start with are slow ones that turn files into other files, such as
generating code, packaging, or preparing test data. Don't cache a script whose purpose
is to change something elsewhere, such as deploying, because Struo would skip it on the
next run.

## Cache a script you already have

Say you have a `scripts/build.sh` that builds your project's frontend with npm.
Change its first line so that Struo runs it, and add the `# struo` lines below:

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

Ask Struo for the script's graph. This reads the lines without running the script:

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

The script is a target, and its name is its path. If it
[needs other scripts](/guide/scripted/caching#connect-dependent-scripts), they are in the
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

Because the script is a target, `struo build` can run it by its path, with no other file:

```sh
struo build scripts/build.sh
```

To use its result in the rest of your project, give it a name in your `struo.star`.
Other targets can then depend on it:

```starlark
script(
    name = "frontend",
    path = "scripts/build.sh",
)

genrule(
    name = "archive",
    srcs = ["./frontend"],
    outs = ["frontend.tar.gz"],
    cmd = "tar -czf $@ $(SRCS)",
)
```

`struo build archive` runs the script first, then packs the `dist/` it wrote. When
nothing changed, it does neither. You don't repeat the inputs and outputs here, because
Struo reads them from the script.

You can still run `./scripts/build.sh` yourself. It keeps its saved results apart from
those of `struo build`, so each of them runs the script once before it can skip it. In
the graph, a script with a `remote` line needs `struo build --remote`.

If Struo already [understands your project](/guide/graph/ecosystems), it finds the
targets for your builds, and you only name the scripts around them.

## Next steps

- [Inputs and Outputs](/guide/scripted/caching): environment variables, scripts
  that depend on other scripts, and sharing between computers.
- [Let an agent check the script](/guide/scripted/caching#let-an-agent-check-the-script):
  find an input you forgot.
- [Use Struo in CI](/guide/ci): set up a shared cache and reuse script results.
