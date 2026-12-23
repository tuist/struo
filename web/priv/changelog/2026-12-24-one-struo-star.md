---
title: One struo.star for the whole repository
date: 2026-12-24
---

Struo now reads one file: `struo.star` at the root of your repository. It holds
your settings and declares every target.

Struo ignores `struo.toml` files, and `struo.star` files in subfolders, without a
warning. Before you update, declare their targets and settings in the root
`struo.star`. [Syntax](/guide/syntax) shows how to write it.

Targets in a subfolder now sit in a function, which
[`directory`](/reference/manifest#directories) connects to the folder:

```starlark
def greeting():
    rust_library(name = "greeting", srcs = ["src/lib.rs"], edition = "2024")

directory("crates/greeting", greeting)
```

Large repositories can keep that function in a `.star` file next to the code and
`load` it, so each team still owns its own file.

Struo no longer searches your folders for manifests and projects. In a test
repository with 42,000 folders and 1,000 targets, listing the targets went from
4 seconds to 0.14.

Projects such as a `Cargo.toml` or a `mix.exs` still work without any Struo file
when they are at the root. If yours are only in subfolders, name them in a
`struo.star` at the root:

```starlark
workspace(projects = ["ios", "services/*"])
```

`struo query targets` explains it when it finds nothing.

Loops and triggers follow the same rule: declare them in `struo.star` or in a file it
loads. The `workflows` folder is no longer special.
