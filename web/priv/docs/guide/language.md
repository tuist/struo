# Language

Struo has one language for describing your project: what it's made of, how to build
and test it, and the workflows around it. You describe each part once, and people,
CI, and coding agents all use it.

You may not need to write any of it. Struo reads
[projects it understands](/guide/graph/ecosystems), such as a Cargo workspace or an
Xcode project, and you add only what they don't say.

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

You can write the graph in `struo.toml` or in Starlark. A loop needs Starlark, because
it's a function. [Syntax](/guide/syntax) shows both.

## Next steps

- [Syntax](/guide/syntax): choose between `struo.toml` and Starlark.
- [Graph](/guide/graph/): declare your first target.
- [Loops](/guide/loops): repeat work until it's accepted.
