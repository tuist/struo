# Connecting Scripts

When one script reads what another writes, running them in the wrong order can
leave you with an old result. Connect the scripts with `needs` and you can run
just the last one. Struo works out which scripts must run first and which results
it can reuse.

```sh
# struo needs "./sort.sh"
```

Add this line to a script that removes duplicate names from a sorted list.
If you rearrange the original names, the input to `sort.sh` changes. The sorted list stays
the same, so Struo can skip the second script. [Try it in a temporary directory](/examples/script-dependency).

::: cards
- reload [Connect two scripts](/reference/prelude/script): Run the last script and let Struo handle the order.

  Find two scripts where one reads the other's output. Use https://struo.run/docs-markdown/guide/scripted/connecting to connect them locally. If either is unsafe to repeat or you can't establish the dependency, stop and tell me. Inspect the graph, then test in a disposable copy with the generated file missing. Show that the final script gets the right input and that unchanged work is reused.
:::

<!-- reference -->

## Connect two scripts

For example, `uniq` only removes duplicates that appear next to each other.
If you already have a script that sorts a list, you can reuse it before calling
`uniq`.

Save both scripts beside a file called `names.txt`, with one name per line.
The first script, `sort.sh`, writes the sorted list:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "sorted.txt"

LC_ALL=C sort names.txt > sorted.txt
```

The second script, `unique.sh`, names `sort.sh` in a `needs` line. Struo treats
`sorted.txt` as an input of `unique.sh` automatically.

```sh
#!/usr/bin/env -S struo exec -- sh
# struo needs "./sort.sh"
# struo output "unique.txt"

LC_ALL=C uniq sorted.txt > unique.txt
```

Make both scripts executable with `chmod +x sort.sh unique.sh`, then run
`./unique.sh`. Struo runs `sort.sh` first or restores `sorted.txt` from the
cache. Try rearranging the lines in `names.txt` and running `./unique.sh` again.
Whether Struo runs `sort.sh` or restores its output, the sorted list stays the same, so Struo can reuse
`unique.txt`.

## Inspect the graph

To see the relationship without running either script, ask for the last target:

```sh
struo query targets unique.sh
```

Each script is a [target](/guide/concepts#target) with one action. The `needs`
line under `unique.sh` points to `sort.sh`. If a script needs several others,
add a `needs` line for each one. Struo can run independent scripts in parallel.

## Use a script in a target

You can build a script by path with `struo build unique.sh`. To let other targets
use its result, give it a name in `struo.star`:

```starlark
script(
    name = "names",
    path = "unique.sh",
)

genrule(
    name = "count",
    srcs = ["./names"],
    outs = ["count.txt"],
    cmd = "wc -l < $(SRCS) > $@",
)
```

`struo build count` counts the lines in `unique.txt`. Struo reads the inputs
and outputs from the scripts, so you don't repeat them in `struo.star`.

Running `./unique.sh` directly and building it with `struo build` use separate
cached results. Each runs the script once before it can skip it. If a script
declares a `remote` provider, use `struo build --remote` to build it remotely.

## Next steps

- [Trace a script dependency](/examples/script-dependency): see when changing the first script's input leaves the second script's result usable.
- [Verification](/guide/scripted/verification): check for missing inputs and inconsistent results.
- [Graph](/guide/graph/): connect other targets in your project.
