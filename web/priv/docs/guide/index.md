# Guides

Start with one task your team repeats. If a script packages a folder, Struo can reuse the archive when the files haven't changed. The rest of your build can stay as it is.

- [Get started](/guide/getting-started) to install Struo and run your first task.
- [Find your project type](/guide/graph/ecosystems) to see what Struo can read from your existing files.
- [Connect your agent](/guide/harness) to inspect your project without running a build.

Want to try Struo outside your project? [Run an example](/examples) in a temporary directory.

If you run a service that other teams will connect to Struo, start with [Building a Provider](/reference/infrastructure/providers).

::: cards
- folders [Explore my project](/reference/cli/query): Ask your agent what Struo recognizes and where you could reuse work.

  Inspect this project without changing files or running builds. Read https://struo.run/docs-markdown/guide/graph/ecosystems and the entry for this project type. Use `struo_query_workspace` through MCP if connected, or `struo query workspace --format json` if the CLI is available. Check the workspace path before comparing what Struo found with the project's own configuration. Show me one task worth caching and the smallest next step. Report any loading errors and distinguish what you verified from what you inferred.
:::

<!-- reference -->

## What that looks like

To reuse an archive, tell Struo which files the script
reads and which file it writes:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../site"
# struo output "../build/site.tar.gz"
# struo cwd ".."

set -eu
mkdir -p build
tar -czf build/site.tar.gz -C site .
```

The first run does the work. Run it again and Struo hands back
`build/site.tar.gz` without running the script. Edit a file in `site/` and the
script runs once more. [Scripts](/guide/scripted/) shows how to do this with one of
yours.

## What you can do with it

Each step works without the next one, so stop wherever you have what you need.

1. **Reuse the work of a script.** Add a few comment lines to a script you
   already have. See [Scripts](/guide/scripted/).
2. **Build and test a whole project.** Struo reads projects such as Cargo, Go
   modules, Xcode, and Mix, and works out what depends on what. See
   [Find Your Project Type](/guide/graph/ecosystems).
3. **Share results with your team and CI.** What one computer finished, the
   others download. See [Use Struo in CI](/guide/ci).
4. **Run work on other computers.** Send slow steps to remote workers. See
   [Remote Execution](/guide/infrastructure/remote-execution).
5. **Automate the workflow around it.** Combine builds and tests with commands,
   people, and coding agents, and repeat until the result is accepted. See
   [Loops](/guide/loops).

Coding agents use the same commands and the same saved results as you do. See
[Connect a Coding Agent](/guide/harness).

## Next steps

- [Why Struo](/guide/why): the problem it solves, and when you don't need it.
- [Connect your agent](/guide/harness): check what Struo recognizes in your project.
