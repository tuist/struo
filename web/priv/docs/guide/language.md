# Language

Before you copy your project's build rules into `struo.star`, check what Struo can read from your [existing project files](/guide/graph/ecosystems). You may only need to describe what happens after the build.

For example, a test depends on a library. That relationship belongs in the [graph](/guide/graph/), the map of what depends on what. A decision to ask for approval after the test passes belongs in a [loop](/guide/loops). You write both in [Starlark](/guide/graph/starlark), a language that resembles Python. See [Syntax](/guide/syntax) for how to organize your `struo.star` file.

::: cards
- file_text [Find what your manifest needs](/reference/manifest): Check what Struo already knows before you add rules.

  Compare `struo query targets` with the project files and any root `struo.star`. Using https://struo.run/docs-markdown/reference/manifest and https://struo.run/docs-markdown/reference/prelude/loop, show me which dependencies Struo already knows about and which decisions in our workflow belong in a loop. Cite the files or command output behind each recommendation. Don't edit files or run targets. If discovery fails, report why.
:::

<!-- reference -->

## The graph: what exists

The [graph](/guide/graph/) holds the parts of your project, called targets, and what
each one depends on. You never say in which order things run. Struo works that out
from the dependencies, runs each piece at most once, and reuses what hasn't changed.

Two more things you can describe are part of the graph:

- [Configurations](/guide/graph/configuration) build the same targets for another
  platform or in release mode.
- [System dependencies](/guide/graph/system-dependencies) add tools and libraries that
  don't come from your project, such as a compiler.

## Loops: what to do, and when to stop

A [loop](/guide/loops) is a function, so you set the order. It can repeat a step, take
another path, or wait for a person, which a graph can't do.

The two work together. A loop is a target like any other, and it builds and tests the
targets in the graph, so it reuses their results too.

## How you write it

You write both in Starlark, in one `struo.star` file at the root of your repository.
[Syntax](/guide/syntax) shows how.

## Next steps

- [Syntax](/guide/syntax): see how the file is written.
- [Graph](/guide/graph/): declare your first target.
- [Loops](/guide/loops): repeat work until it's accepted.
