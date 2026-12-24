# Struo SDKs

A Struo SDK is a library that lets your program use Struo directly, without starting the `struo`
command. Your program can use it to:

- **Skip work that is already done.** Save the result of a slow step, and restore it the next time
  the same step comes up, on this computer or on any other that shares the cache.
- **Build a graph.** Describe [targets and what each depends on](/guide/graph/), and Struo builds them
  in the right order and reuses results it already has. Commands run on your program's machine or on a
  remote execution provider.
- **Run one command remotely.** Send a command and its files to an execution provider, and get the
  files it produces back.

To cache a command or script you already have, you don't need an SDK. Add a few
[header comments](/guide/scripted/) or use the [command line](/reference/cli/).

## Choose a language

- [Rust](/guide/sdk/rust)
- [Elixir](/guide/sdk/elixir)
- [Swift](/guide/sdk/swift)
- [Ruby](/guide/sdk/ruby)
- [JavaScript](/guide/sdk/javascript), for Node.js and browsers
- [C](/guide/sdk/c), and any language that can call C

Results are compatible between languages, so a Ruby tool can read what a Rust tool saved. The
[SDK reference](/reference/sdk) lists what they all share, such as error kinds and memory limits.
