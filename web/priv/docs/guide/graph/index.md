# Graph

If two apps share a library, you can build it once for both. Edit one app and you can leave the other alone.

Struo calls each app or library a **target**. The **graph** shows which targets depend on each other. Struo reads those connections from [project files it recognizes](/guide/graph/ecosystems), so you only need to describe what's missing.

::: cards
- checkup_list [Try one graph target](/reference/cli/query/targets): Build and test one part of your project, then check what Struo reuses.

  Help me try Struo on one part of this project. Read https://struo.run/docs-markdown/guide/graph for the exact steps. Inspect native project files first and avoid adding declarations for targets Struo can discover.

  Choose a safe local build and test target after reviewing project scripts. Build, list target names and commands, and test the chosen target. Repeat the build and show which results were reused. If a declaration is needed, keep it to one target and validate it before building.

  Keep changes local and preserve the native build. Ask before downloads, installations, or scripts that affect anything outside the project. Do not push, publish, deploy, or change shared infrastructure. Report the diff, commands, and verification gaps.
:::

<!-- reference -->

For example, Struo can read a `Cargo.toml` or an Xcode project. Build targets
you declare yourself by name or with `struo build --all`.

## Start from a native project

Run Struo at the root of the project, without adding any files:

```sh
struo build
struo test
struo query targets
```

`struo query targets` lists what Struo found. For a small Rust program:

```text
targets:
  cargo (cargo_workspace) [build]
  cargo_wordcount (rust_library) [build]
  cargo_wordcount_unit_tests (rust_test) [build, test, test-discovery]
  cargo_wordcount_bin_wordcount (rust_binary) [build, run]
```

Each line shows a target's name, its kind, and the commands it accepts. Use the
name to work with one target:

```sh
struo run cargo_wordcount_bin_wordcount
```

Struo doesn't change your project files. Your native tools keep working, and you
keep adding dependencies the way you do today.

[Find Your Project Type](/guide/graph/ecosystems) lists the projects Struo reads.

### Choose what to build

Without a name, `struo build`, `struo test`, and `struo lint` work on your
project's own targets and leave out those of its dependencies. Add `--all` to
include them. A target that only your `struo.star` declares can be left out too,
so build it by name or with `--all`.

## Start with one target

Declare a target when Struo can't find one on its own. This happens when your
project has no native build file, or when one step sits outside it, such as
generating a file. You declare every target in one file, the `struo.star` at the root of
your repository. [Syntax](/guide/syntax) explains the language it uses.

Create `config/settings.txt`, then save this as `struo.star`:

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

- `directory` says where the targets of a function live, so paths such as
  `settings.txt` start from `config/`. Targets for the root need no function.
- `genrule` is the target's kind. This one runs a shell command.
- `name` is yours to choose. Together with the directory, it makes the full
  name `config/settings`.
- `srcs` lists the files it reads.
- `outs` and `cmd` are settings of this kind. In `cmd`, `$<` stands for the
  source file and `$@` for the output file.

Build it and look at the result:

```sh
struo build config/settings
cat .struo/out/config/settings/settings.upper.txt
```

Struo puts everything it builds under `.struo/out/`. Add `.struo/` to your
`.gitignore`.

### Find the right kind

```sh
struo query target-kinds
struo query schema genrule
```

The first command lists every kind with its examples. The second shows the settings
one kind accepts. An example is a small working project. Read one to see which
settings go together:

```sh
struo query example genrule genrule-minimal
```

Its file names and target names are samples. Use the paths your project has.

The [target kind reference](/reference/prelude/) has the same information with
examples.

## Connect targets with dependencies

To use what another target produces, name it. This target, in the same
`config` function, reads the file from the previous one:

```starlark
    genrule(
        name = "report",
        srcs = ["./settings"],
        outs = ["report.txt"],
        cmd = "wc -c < $< > $@",
    )
```

`struo build config/report` builds `settings` first. Change `settings.txt` and
both run again. Change nothing and neither does.

Most kinds list what they depend on in `deps` instead. A test for a Rust library
in the same directory has `deps = ["./greeting"]`, for example. The kind's page
says which one to use.

A name can be written three ways:

| Name | Refers to |
| --- | --- |
| `./settings` | A target in the same directory. |
| `../tools/format` | A target in a nearby directory. |
| `config/settings` | A target by its full name, from the project root. |

### Limit who can use a target

By default, any target can depend on any other. `visibility` restricts that, for
example to keep an internal library internal:

```starlark
rust_library(
    name = "internal_support",
    visibility = ["package:apps/ios", "subtree:tests"],
)
```

`private` allows only the same directory. `package:` allows one directory, and
`subtree:` allows a directory and everything below it. You can also list the full
name of one target. A target that isn't allowed fails to build, and the error
says which entry would allow it.

## Build, run, test, and lint

The commands are the same for every language:

```sh
struo build apps/server
struo run apps/server
struo test apps/server_tests
struo lint quality/python
```

- [`build`](/reference/cli/build) produces files.
- [`run`](/reference/cli/run) builds the target and starts it. Struo prints what
  the program printed when it finishes. Pass arguments after `--`.
- [`test`](/reference/cli/test) builds and runs tests.
- [`lint`](/reference/cli/lint) reports problems in the code.

`struo query verbs <target>` lists the commands one target accepts.

### Compare two fresh builds

`struo build --verify-reproducible <target>` builds a target twice and compares
the results. See [Checks](/reference/checks#check-repeated-execution).

### Inspect the graph from a build

Tools that need the complete graph can add `--graph-inventory` to a build with
JSON output. The result then lists the target and everything it depends on:

```sh
struo --format json build <target> --graph-inventory
```

Add `--graph-inventory-srcs` to include sources, and
`--graph-inventory-attr KEY` to include one setting. The command fails if any
part of the graph couldn't be worked out, so a list you receive is complete.

## Select configuration-specific values

A setting can depend on the platform or build mode, so one target covers several
variants:

```starlark
sdk_frameworks = select({"ios": ["UIKit"], "macos": ["AppKit"]}),
```

[Configurations](/guide/graph/configuration) shows how to set and switch them.

## Extend the graph with local modules

If no kind fits, you can write your own in
[Starlark](https://starlark-lang.org/), a small language that resembles Python.
Load it in `struo.star` and call it like a built-in kind:

```starlark
load("rules/stamp.star", "stamp")

stamp(name = "version", text = "hello 0.1.0")
```

[Write your own target kind](/guide/graph/starlark#write-your-own-target-kind)
has a short example.

## Next steps

- [Find Your Project Type](/guide/graph/ecosystems): Explore your
  language or build tool.
- [Configurations](/guide/graph/configuration): build for several platforms or
  modes.
- [System Dependencies](/guide/graph/system-dependencies): give a target a tool
  or library without installing it.
- [Loops](/guide/loops): decide what happens after a build or test, such as
  trying again or asking a person.
