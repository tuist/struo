# Syntax

You can write Struo's [language](/guide/language) in two ways: as plain settings in
`struo.toml`, or as code in Starlark. Starlark can say everything `struo.toml` can, and
more.

## Two ways to write it

This target turns a text file into upper case. In `struo.toml`:

```toml
# config/struo.toml
[[target]]
name = "settings"
kind = "genrule"
srcs = ["settings.txt"]

[target.attrs]
outs = ["settings.upper.txt"]
cmd = "tr a-z A-Z < $< > $@"
```

In `struo.star`, which uses [Starlark](https://starlark-lang.org/), a small language
that resembles Python:

```starlark
# config/struo.star
genrule(
    name = "settings",
    srcs = ["settings.txt"],
    outs = ["settings.upper.txt"],
    cmd = "tr a-z A-Z < $< > $@",
)
```

Both declare the same target.

## Which one to use

Start with `struo.toml`. It's a plain list of targets and settings, and enough for most
projects.

Use [Starlark](/guide/graph/starlark) when you need functions or conditions, for example
because many targets look alike. [Loops](/guide/loops) and
[new kinds of target](/guide/graph/starlark#write-your-own-target-kind) are functions, so
they always need it.

A directory has one file or the other, and a project can mix both.

## Next steps

- [Starlark](/guide/graph/starlark): write a small project in Starlark, step by step.
- [`struo.toml` reference](/reference/manifest): every setting.
- [Graph](/guide/graph/): declare your first target.
