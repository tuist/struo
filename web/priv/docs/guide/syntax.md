# Syntax

Instead of remembering a command and its input and output paths, give the job a name. In Struo, that named job is a target. For example, `struo build settings` can turn the text in `settings.txt` into uppercase in `settings.upper.txt`.

Use [Starlark](https://starlark-lang.org/), a language that resembles Python, to write [Struo declarations](/guide/language) in `struo.star` at the root of your project. For larger projects, load other files from that one.

::: cards
- file_text [Declare a text transformation](/reference/manifest): Build the uppercase file twice and check whether the second build reuses it.

  Read https://struo.run/docs-markdown/guide/syntax for the exact steps and linked references. Add the text-to-uppercase example as a local target, adapting its name and paths to avoid overwriting existing files. Reuse the root `struo.star` and its directory conventions.

  Check that the command and required tools are available before running it. Validate the declaration, build the target, and compare the output with the expected uppercase text. Build again unchanged and report the commands, output contents, and cache result. Keep all edits and outputs inside this project. Do not commit, push, deploy, or change shared infrastructure; report missing prerequisites instead of installing tools without approval.
:::

<!-- reference -->

## Declare a target

Every kind of target is a function. Call it with the target's name and its settings:

```starlark
# struo.star
genrule(
    name = "settings",
    srcs = ["settings.txt"],
    outs = ["settings.upper.txt"],
    cmd = "tr a-z A-Z < $< > $@",
)
```

This target turns a text file into upper case, and you build it with
`struo build settings`. The settings of the whole project are functions too:

```starlark
local_cache(max_size = "50GB")
```

## Give each directory its targets

Most repositories keep their code in directories. `directory` says which one a group of
targets belongs to:

```starlark
def config():
    genrule(
        name = "settings",
        srcs = ["settings.txt"],
        outs = ["settings.upper.txt"],
        cmd = "tr a-z A-Z < $< > $@",
    )

directory("config", config)
```

Paths inside the function start from `config/`, and the target's full name is
`config/settings`. The function is only a way to group the targets, so any name works.

## Split a large file

When the file gets long, or a team wants to own its part, move a function next to the
code it describes and `load` it:

```starlark
# apps/shop/targets.star
def shop():
    rust_library(name = "cart", srcs = glob(["src/**/*.rs"]), edition = "2021")
```

```starlark
# struo.star
load("apps/shop/targets.star", "shop")

directory("apps/shop", shop)
```

`struo.star` still shows everything the repository declares, and Struo reads only the files
it loads. Teams can approve changes to their own file, and two people who change
different files don't get merge conflicts.

## Repeat and decide

Use a function when several targets look alike, and `if` and `for` inside it when they
differ. [Loops](/guide/loops) and
[new kinds of target](/guide/graph/starlark#write-your-own-target-kind) are functions as
well.

## Next steps

- [Starlark](/guide/graph/starlark): write a small project, step by step.
- [Manifest reference](/reference/manifest): every setting.
- [Graph](/guide/graph/): declare your first target.
