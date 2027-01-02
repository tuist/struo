# Scripts

Most projects have a few slow scripts that turn some files into others. They generate code, package an app or prepare test data, and they do all the work again even when nothing has changed.

Struo can skip that work if it knows what a script reads and what it writes. You tell it with comments at the top of the script, in whatever language the script is in. The script stays where it is and runs the way it always has, and you don't need a `struo.star`.

## Describe what a script reads and writes

Here is a script that sorts a list of names. The first line makes Struo run it, and the `# struo` comments, called **headers**, name the files:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"

LC_ALL=C sort names.txt > sorted.txt
```

Save it as `sort.sh`, next to a `names.txt` with a few names in it. Then run it, delete the result and run it again:

```sh
chmod +x sort.sh
./sort.sh
rm sorted.txt
./sort.sh
```

```text
struo: cache miss action=da0993118b9f… exit=0
struo: cache hit action=da0993118b9f… exit=0
```

`sorted.txt` is back, and `sort` ran only once. The second time, Struo saw the same script and the same `names.txt`, so it restored the file it had saved. Add a name to the list and the script runs again.

This suits scripts you run for the files they write. Don't do it to a script you run for its effect, such as a deployment, because Struo would skip the second one.

## List everything that changes the result

Real scripts depend on more than one file. This one builds a website with npm:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/"
# struo input "../package.json"
# struo input "../package-lock.json"
# struo output "../dist/"
# struo env "NODE_ENV"
# struo fingerprint "node --version"
# struo cwd ".."

npm run build
```

An `input` can be a file, a directory with everything in it, or a pattern such as `../src/**/*.ts`. Paths start at the script's own directory. The script file is always an input, so you don't list it.

Some things that change the result aren't files. `env` passes an environment variable to the script and compares its value. The script sees no others, except `PATH` and `HOME`. `fingerprint` runs a short command and compares what it prints, so here a new version of Node.js builds the site again. `cwd` only sets the directory the script runs in.

For each thing you wonder about, ask whether changing it could change what the script writes. If you leave out something that does, you get an old result back. If you list something that doesn't, such as a log file, the script runs more often than it needs to.

Check your headers without running the script:

```sh
struo query targets scripts/build.sh
```

Struo prints the inputs and outputs it understood. If you misspell a header, it stops and suggests the one you meant.

## Find an input you forgot

It's easy to miss a file. This `greet.sh` reads two files and declares only one:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "message.txt"

cat greeting.txt names.txt > message.txt
```

Run it with nothing but its declared inputs:

```sh
struo exec --sandbox inputs -- sh greet.sh
```

```text
cat: greeting.txt: No such file or directory
struo: cache miss action=94ef1cc5a9ee… exit=1
```

Struo ran the script in a temporary directory that holds only the files it declares, so the missing one shows up by name. Write the interpreter as it is in the script's first line: `sh` here, or `/bin/sh` for a script that starts with `#!/bin/sh`. `struo build` and `struo test` accept `--sandbox inputs` too.

The check can't see a file the script opens by its full path, a program installed on your computer, or something it downloads. Node.js also still finds your project's `node_modules`, so declare the lockfile to cover those packages.

To find downloads, turn the network off:

```sh
struo exec --network deny -- sh greet.sh
```

This needs macOS, or Linux 5.11 or later. It doesn't work for scripts with `fingerprint`, `use` or `tool` headers.

To see it happen, follow the [missing input example](/examples/missing-input), where you leave out a file on purpose and then add it.

## Connect scripts

Often one script needs what another writes. This one, `unique.sh`, removes the repeated names from the sorted list:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo needs "./sort.sh"
# struo output "unique.txt"

LC_ALL=C uniq sorted.txt > unique.txt
```

`needs` means you only ever run the last script. Struo runs `sort.sh` first if it has to, and treats `sorted.txt` as an input of `unique.sh`. If a script needs several others, add a line for each, and Struo runs the independent ones at the same time.

Now put the names in `names.txt` in a different order and run `./unique.sh`. It's a cache hit. The list changed, but once sorted it's the same, so `unique.sh` has nothing new to do. You can follow this step by step in [Trace a script dependency](/examples/script-dependency).

## Use a script from a target

Two connected scripts already form a small [graph](/guide/graph). To let the rest of your project use their result, give the last script a name in `struo.star`:

```starlark
script(name = "names", path = "unique.sh")

genrule(
    name = "count",
    srcs = ["./names"],
    outs = ["count.txt"],
    cmd = "wc -l < $(SRCS) > $@",
)
```

`struo build count` runs both scripts and counts the lines. Struo reads the inputs and outputs from the headers, so you don't repeat them. `./unique.sh` and `struo build` keep separate results, so each runs the script once before it can skip it.

## Share results between computers

A result you have can save your teammates and CI the same work. Once you [connect a remote cache](/guide/infrastructure), Struo saves script results there, and another computer downloads them instead of running the script. The script doesn't change.

Two computers share a result when everything you declared is the same on both. They don't compare `PATH` and `HOME`, which usually differ between people. That leaves two cases where you need a header:

- The result depends on the version of a program. Add a `fingerprint` for it, or let Struo [download the same version for everyone](/guide/tools).
- The result contains one of those variables, or the script reads files in the home directory. Add `# struo env "HOME"`, and only computers with the same value share it.

On Windows, a script you run directly always compares `HOME` when it's set.

To run a heavy script on another computer, name your [execution provider](/guide/infrastructure/remote-execution) in a header:

```sh
# struo remote "workers"
```

The other computer gets only the files you declared, so find the missing ones first.

## Check repeated execution

Sharing works best when the same inputs always give the same files. Some commands break that. Say `stamp.sh` writes the current time to `stamp.txt`. Run it twice from scratch and compare:

```sh
struo exec --verify-reproducible --script -- sh stamp.sh
```

```text
verification 01a2d2f4-1661-7074-9b53-5528b163ecdf failed: script stamp.sh
  artifacts: DIFFER
  artifact stamp.txt: content
    trial 1 excerpt: "603414106\n"
    trial 2 excerpt: "606093842\n"
```

Struo does this in copies of your project and leaves your own files alone. It also runs everything the script needs twice, so don't use it on work that changes something elsewhere. For a target, run `struo build --verify-reproducible <target>`.

A pass means that two runs on this computer agreed. Another computer could still differ. The files from both runs stay in `.struo/verifications/` until you delete them, and `struo query verification <ID>` prints the report again.

## Run a script every time

Some scripts must always run, such as one that asks a server for something. Add `# struo uncached`. The scripts it needs can still be skipped.

Struo also runs a script again if one of its inputs changed during the last run, or if the script writes to its own inputs. It doesn't notice a file that is added to an input directory while the script runs.

## Write scripts in any language

The headers go after whatever your language uses for comments: `#`, `//`, `;`, `--`, `%` or `'`. The same sort in two other languages:

::: code-group
```python [Python]
#!/usr/bin/env -S struo exec -- python3
# struo input "names.txt"
# struo output "sorted.txt"

from pathlib import Path

names = Path("names.txt").read_text().splitlines()
Path("sorted.txt").write_text("".join(name + "\n" for name in sorted(names)))
```

```js [Node.js]
#!/usr/bin/env -S struo exec -- node
// struo input "names.txt"
// struo output "sorted.txt"

const fs = require("node:fs");
const names = fs.readFileSync("names.txt", "utf8").trimEnd().split(/\r?\n/);
fs.writeFileSync("sorted.txt", names.sort().join("\n") + "\n");
```
:::

If you can't change a script's first line, name the interpreter when you call it, as in `struo exec -- python3 sort.py`. The [header reference](/reference/prelude/script_file#script-headers) has every header, including the one that keeps symbolic links in an output.

## Read next

A script that works for you can still fail for a teammate who doesn't have the programs it calls. [Tools](/guide/tools) shows how a script declares them. When you have more than scripts to describe, go on to the [graph](/guide/graph).
