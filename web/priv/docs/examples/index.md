# Examples

Each example is a small project you create in a temporary directory, run, and then change to see what Struo does about it. They take a few minutes, and none needs an account. You need [Struo](/guide/getting-started#installation) and a shell on macOS or Linux, plus whatever the row lists.

## Scripts

Tell Struo what a script reads and writes, and it can skip the run when nothing changed.

::: examples
- [Restore a cached file](/examples/restore-a-file) (Shell): Delete an output and get it back without running the script.
- [Trace a script dependency](/examples/script-dependency) (Shell): Chain two scripts and change the first one's input.
- [Find a missing input](/examples/missing-input) (Shell): See a stale result happen, then find the file the script forgot to declare.
- [Pin a script's tool](/examples/pin-a-tool) (Shell, network): Run a script with a version of jq that everyone shares.
:::

## Builds

Build projects from the files they already have, or connect steps yourself.

::: examples
- [Build a Cargo workspace](/examples/cargo-workspace) (Rust): Edit a program and leave its library alone.
- [Build a Go module](/examples/go-module) (Go): Find the packages, programs and tests of an ordinary Go project.
- [Generate a file for a build](/examples/generated-header) (C compiler): Write a header from a template before compiling the code that includes it.
:::

## Tests

Run the tests a change needs, across languages.

::: examples
- [Preview affected tests](/examples/affected-tests) (Shell): Compare a change to one component with a change to a shared file.
- [Run tests in two languages](/examples/test-suite) (Node.js, pytest): Check a web app and its service with one command.
:::

## Workflows

Combine checks with decisions and events.

::: examples
- [Wait for a person](/examples/wait-for-a-person) (Node.js, Git): Pause after the tests for a yes or no, then continue.
- [Run tests when a branch changes](/examples/branch-trigger) (Node.js, Git): Try a CI rule on your computer.
:::

## Sharing

Use results that another computer already produced.

::: examples
- [Share results between two checkouts](/examples/shared-cache) (Shell): Run a cache server and reuse work done somewhere else.
:::

## Starters for other project types

Struo also carries a starter for most [target kinds](/reference/prelude/). To print the files of one for Swift, Kotlin, Elixir or another stack, run the `struo query example` command on its page:

```sh
struo query example node_test node-test-minimal
```
