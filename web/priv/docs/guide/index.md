# Introduction to Struo, an Automation Language

Struo is an open-source automation language. You describe your builds, tests,
scripts, and workflows once, and people, CI, and coding agents all run them the
same way. Struo reads the projects you already have, so you write only what they
don't say.

Remote caching, remote execution, and observability come from the
[infrastructure providers](/guide/infrastructure/) you choose. You can change
providers without rewriting your automation, or use none and run everything on
your own computer.

Struo also remembers what each piece of work produced, and gives you that result
back until something it depends on changes.

## What that looks like

Say packaging your site takes a minute. You tell Struo which files the script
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
- [Getting Started](/guide/getting-started): install Struo and pick what you want
  to do.
- [Key Concepts](/guide/concepts): the seven words the rest of the guide uses.
