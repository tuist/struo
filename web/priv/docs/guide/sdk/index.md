# Struo SDKs

If your tool needs a build result that another tool already saved, you can read it directly from the cache. Struo's software development kits (SDKs) share a cache format across languages and work without starting the `struo` command.

[Choose a language](#choose-a-language) to try the SDK in your project.
If you already have a [script](/guide/scripted/), you can cache it without adding a library.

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
