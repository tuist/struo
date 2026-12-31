# Struo SDKs

If your tool needs a build result that another tool already saved, you can read it directly from the cache. Struo's software development kits (SDKs) share a cache format across languages and work without starting the `struo` command.

Choose [Rust](/guide/sdk/rust), [Elixir](/guide/sdk/elixir), [Swift](/guide/sdk/swift),
[Ruby](/guide/sdk/ruby), [JavaScript](/guide/sdk/javascript), or [C](/guide/sdk/c).
If you already have a [script](/guide/scripted/), you can cache it without adding a library.

::: cards
- checkup_list [Choose an SDK integration](/reference/sdk): Match one local caching task to your project's language.

  Help me add one small Struo SDK integration in this project. Read https://struo.run/docs-markdown/guide/sdk for exact steps and follow the linked page for the project's existing language.

  Identify a step whose result could be reused and explain what its action key must include. Start with a focused test using a new temporary local cache: store and retrieve a result, verify an identical key hits, and verify a changed declared input misses. Report the chosen SDK, test command, and results. If header comments or the CLI fit better, explain that before adding a dependency.

  Keep changes local. Do not configure remote services, delete existing cache data, or commit.
:::

<!-- reference -->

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
