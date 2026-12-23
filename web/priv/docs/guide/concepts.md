# Key Concepts

Seven words carry most of this guide. Read them once here, with one small project
as the example: a website with a packaging script and some tests.

## Action

An action is one command Struo runs, together with what it reads, what it
writes, and the settings that affect it.

Packaging the site is an action. It reads `site/`, writes
`build/site.tar.gz`, and runs `tar`.

## Cache

The cache is where Struo keeps finished actions. Before running an action, Struo
looks for a saved result with the same command, the same inputs, and the same
settings.

- A **cache hit** means it found one. Struo restores the output files and prints
  what the command printed the first time.
- A **cache miss** means it didn't, so the command runs and its result is saved.

The cache starts on your computer. Everything on that computer shares it,
including other copies of the same repository.

## Target

A target is a named part of a project that you can build, test, run, or lint. A
library, an app, and a test suite are each one target. You use the name on the
command line:

```sh
struo build website
struo test website_tests
```

Building one target can run many actions, such as one per compiled package.

Every target has a **target kind**, which says what it is. A `rust_binary` can
be built and run. A `jest_test` can be tested. The guide and the output of
`struo query` sometimes call these commands the target's verbs.

## Graph

Targets depend on each other: the app needs the library, and the tests need the
app. The graph is all the targets and those connections.

It is what lets Struo build only what a target needs, run independent work at
the same time, and tell which tests a changed file can affect.

You rarely write the graph by hand. For a project Struo understands, it reads
the graph from your existing files. `struo query targets` shows it.

## Loop

A loop is a function that decides what happens next. It can run the website's
tests, ask a person whether the result is ready, and try again or stop. The
graph says what exists, and a [loop](/guide/loops) says what to do with it.

## `struo.toml`

`struo.toml` is Struo's one configuration file. Many projects don't need it. Add
it when you want to share a cache, or to declare a target Struo can't find on its
own.

You can write the same content as `struo.star` in Starlark, a small language
that resembles Python. Most of this guide shows `struo.toml`, and
[Syntax](/guide/syntax) compares the two.

## Infrastructure provider

An infrastructure provider is a service or storage bucket outside your computer.
It can do two things, and you choose each separately:

- Hold a **shared cache**, so one computer reuses what another finished.
- Do **remote execution**, so an action runs on another computer.

You need neither to start.

## Next steps

- [Scripts](/guide/scripted/): turn a script you have into an action.
- [Find Your Project Type](/guide/graph/ecosystems): see the targets in a
  project you have.
- [Use Struo in CI](/guide/ci): share one cache between CI and your team.
