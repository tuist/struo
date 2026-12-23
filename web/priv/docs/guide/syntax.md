# Syntax

You write Struo's [language](/guide/language) in [Starlark](https://starlark-lang.org/),
a small language that resembles Python. Everything goes in one file, `struo.star`, at the
root of your repository.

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
