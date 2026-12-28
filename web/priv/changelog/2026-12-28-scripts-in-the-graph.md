---
title: Scripts are part of the graph
date: 2026-12-28
---

Struo can now build an annotated script as a target. Name it by its path, with
no `struo.star` needed:

```sh
struo query targets scripts/bundle.sh
struo build scripts/bundle.sh
```

To let other targets read what a script writes, give it a name with
[`script`](/reference/prelude/script):

```starlark
script(
    name = "bundle",
    path = "scripts/bundle.sh",
)
```

If you already declare `script` targets, replace `script_path` with `path` and
remove `script_runtime`. Struo no longer accepts either attribute, and reads the
program from the script's first line. Those targets used to report success
without running the script. Now they run it.
