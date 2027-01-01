# Struo SDKs

Struo's software development kits (SDKs) let a program of your own use what the `struo` command is built on, without starting that command. They are for people who write a tool or a service, such as a code generator that should skip inputs it has already processed.

If you only want to cache a command or a script you already have, you don't need one. [A few lines in the script](/guide/scripted/) are enough.

Your program can use an SDK to:

- **Skip work that is already done.** Save the result of a slow step, and restore it the next time
  the same step comes up, on this computer or on any other that shares the cache.
- **Build a graph.** Describe [targets and what each depends on](/guide/graph/), and Struo builds them
  in the right order and reuses results it already has. Commands run on your program's machine or on a
  remote execution provider.
- **Run one command remotely.** Send a command and its files to an execution provider, and get the
  files it produces back.

## Choose a language

- [Rust](/guide/sdk/rust)
- [Elixir](/guide/sdk/elixir)
- [Swift](/guide/sdk/swift)
- [Ruby](/guide/sdk/ruby)
- [JavaScript](/guide/sdk/javascript), for Node.js and browsers
- [C](/guide/sdk/c), and any language that can call C

Results are compatible between languages, so a Ruby tool can read what a Rust tool saved. The
[SDK reference](/reference/sdk) lists what they all share, such as error kinds and memory limits.

## Read next

- [SDK Reference](/reference/sdk#design-action-keys): decide what belongs in a cache key before you
  save your first result.
- [Graph](/guide/graph/): learn what targets are, if your program will build them.
