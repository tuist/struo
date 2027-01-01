# The language

You describe your project's automation in Struo's language, and everything else in Struo starts from that description. Commands such as `struo test` read it to find out what to run. An infrastructure provider runs it without knowing anything else about your project.

There's less to write than that sounds, because Struo already [reads many projects](/guide/graph/ecosystems). You describe what their own files leave out.

## Start with a script

The smallest thing you can describe is a script you already have. A few comments say what it reads and writes:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../schema.json"
# struo input "generate-api.js"
# struo output "../src/api.ts"

node generate-api.js
```

You can stop here. The script still runs the way it did, and Struo can now reuse its result. [Scripts](/guide/scripted) covers the other comments you can add.

## Connect work in a graph

Most projects are more than scripts. To describe a library and its tests, write them in a file called `struo.star`, at the root of your repository. Here they are in Rust:

```starlark
rust_library(
    name = "cart",
    srcs = ["src/**/*.rs"],
)

rust_test(
    name = "cart_tests",
    crate = "cart",
)
```

Each of these is a **target**: a part of your project with a name. Each kind of target is a function, and there are [kinds for many languages and tools](/reference/prelude). With `crate = "cart"`, `cart_tests` says which library it needs. All your targets, and what each one needs, make up the [graph](/guide/graph).

You never say in which order things run. Struo works that out from the graph, which is also how it knows what it can skip or run at the same time.

## Decide what happens next in a loop

A graph can't say "if the tests fail, fix the code and try again". For that you write a **loop**, a function that runs steps in the order you choose:

```starlark
def check(inputs):
    tests = test(["cart_tests"])
    if not tests.ok:
        fail("the tests do not pass")

    answer = ask_person("confirm", question = "Ready to share?", sees = [tests])
    if not answer.ok:
        fail("not ready: %s" % answer.note)

loop(name = "check", run = check)
```

Steps can be tests, commands, coding agents or people. The loop uses the same `cart_tests` as everyone else, so there's no second description of your tests to keep up to date. [Loops](/guide/loops) follows one from its first run to its answer.

## Say when it should run

A [trigger](/guide/infrastructure/triggers) connects an event, such as a push to `main`, with the targets to run. It lives in the same file, so the rule belongs to your project and not to the CI service. Triggers are experimental, and you don't need them to [use Struo in CI](/guide/ci).

## It's Starlark

`struo.star` is written in [Starlark](https://starlark-lang.org/), a small language that looks like Python. You can use variables, functions and conditions, and split a large file into several. [Syntax](/guide/syntax) shows how, and if no kind of target fits your work, you can [write your own](/guide/syntax#write-your-own-target-kind).

Struo can read a `struo.star` without running any of the work it describes. That's what lets you, or your agent, ask what a change affects before running anything.

## Read next

Take a script you run often and [describe what it reads and writes](/guide/scripted). If your project already has a build file, [see what Struo finds in it](/guide/graph/ecosystems) first.
