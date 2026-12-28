# Getting Started

Pick what you want to do, copy its prompt, and paste it to your coding agent. The agent
installs Struo, sets it up in your project, and shows you that it works. To do it
yourself, open the card to read its guide.

## Installation

If you use one of the prompts below, skip this step: your agent does it. Otherwise,
install Struo with [mise](https://mise.jdx.dev/), a tool that installs command line
programs:

```sh
mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"
struo --version
```

If your shell can't find `struo`,
[activate mise](https://mise.jdx.dev/getting-started.html) or put `mise exec --`
in front of each command.

## Choose your path

::: cards
- player_track_next [Speed up an existing project](/guide/graph/ecosystems): Build and test only what changed, in the project you already have.

  Set up Struo in this project, so that code that hasn't changed isn't built or tested again.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/graph/ecosystems and the guide it lists for this kind of project. Links that start with /guide are under https://struo.run/docs-markdown. Then run `struo build` and `struo test` from the root. Don't change the project to make a command pass. If Struo can't build or test something, show me the error and stop there.

  Prove that it works: build twice in a row, then change one source file, build again, and undo the change. Tell me how much was built and how much came from the cache each time. For tests, run `struo --format json test <target>` twice with a test target that `struo test` printed, and show me the `cache` field of the second run.

- file_text [Cache a script and run it remotely](/guide/scripted/): Keep your script. Add a few lines, and a provider for the remote part.

  Cache a script in this project with Struo, so that it's skipped when nothing it reads has changed. Then run it remotely.

  First ask me which script, and which infrastructure provider should run it. If I have no provider, do only the caching. If the script deploys, sends, or changes something outside this project, don't cache it, because a cached run is skipped. Tell me instead.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/scripted/caching for the lines to add, https://struo.run/docs-markdown/reference/checks for finding inputs you missed, and https://struo.run/docs-markdown/guide/infrastructure/remote-execution for the remote part. Declare every file, environment variable, and tool version that can change the result. Keep what the script does the same. Read credentials from environment variables, and never write one to a file.

  Prove that it works. Before you add the remote part, run the script with `struo exec --sandbox inputs -- <interpreter> <script>`, and declare any project file it can't find. Run it normally twice, and show me that the second run is a cache hit. Change one of its inputs, show me that it runs again, and undo the change. If I gave you a provider, also show me a cache miss that ran there.

- users [Share results with CI and your team](/guide/ci): What one computer finished, the others download from your provider.

  Share Struo's results between CI and everyone who works on this project, so that each piece of work is done once.

  First ask me where to keep the results. https://struo.run/docs-markdown/guide/infrastructure lists the options. I create the storage and the credentials. Tell me which ones you need and what to call the secrets.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/ci, then add the provider to `struo.star` and Struo to our CI workflow. Pull requests may read shared results but not publish any. Never write a credential to a file.

  Show me the changes before you commit or push them. Then prove that it works: let CI finish once on the main branch, which publishes the results, and run the same commit again on a new machine. Compare the first `struo build` in both logs. Work that was built in the first run must come from the cache in the second. Some cache hits appear even without sharing, so a hit alone proves nothing.

- checkup_list [Run only the tests a change affects](/guide/graph/test-selection): Skip the tests that a changed file can't break.

  Make our pull requests run only the tests that a change can affect, using Struo.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/graph/test-selection and https://struo.run/docs-markdown/guide/ci. Pass the files that a pull request changes to `struo test --changed-path`. Keep running every test on the main branch. CI must fetch enough Git history to compare with the base branch, and the job must fail if that comparison fails. Otherwise the list of files is empty and every test runs without a warning.

  Before you touch CI, pick a file that few tests depend on, and one that many depend on. Run `struo test --changed-path` with each, and compare the tests that ran with a full `struo test`. If a test that depends on the file was left out, stop and tell me.

  Show me the CI changes before you commit or push them. After the first pull request runs, prove that it works: show me which files it passed to Struo and which tests ran.

- message_circle [Give a coding agent your project](/guide/harness): Let your agent build and test through Struo, and reuse finished work.

  Connect yourself to Struo in this project, so that you use it from now on.

  First ask me whether you may run builds and edit `struo.star`, or only look.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/harness. Add Struo as an MCP server for the agent you are, with the full path of this project. If I said you may only look, leave out `--allow-run` and don't change any file in this project. Otherwise, add the instructions from that page to this project's `AGENTS.md` or `CLAUDE.md`, and keep what is already there.

  If you have to be restarted to see the new tools, tell me how. Afterwards, prove that it works with Struo's own tools, not the terminal: build this project or, if you may only look, list its targets. If a tool fails, show me its error.

- reload [Automate a workflow](/guide/loops): Combine tests, commands, people, and agents in a loop.

  Automate a workflow in this project with a Struo loop.

  First ask me what to automate, what has to pass before it counts as done, and where a person should decide.

  If `struo --version` fails, install it with `mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"`. If mise is missing too, follow https://mise.jdx.dev/getting-started.html.

  Read https://struo.run/docs-markdown/guide/loops. Write the smallest loop that does the job. If it runs tests, use this project's own test targets: `struo test` prints their names. Add agents or a pull request only if I asked for them. Show me the loop, and ask before you commit it, because Struo runs loops from a commit.

  Prove that it works: run it with `struo run`, and show me each step's result. When it asks a person something, pass the question to me and wait. Don't answer it yourself.
:::

If you aren't sure, start with the first one. It needs no account and no new files.

## Next steps

- [Key Concepts](/guide/concepts): the seven words the guide uses, with one
  example.
- [Language](/guide/language): describe what Struo can't read from your project.
- [Infrastructure](/guide/infrastructure/): compare the providers.
