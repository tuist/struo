# Getting Started

Try one build or script without an account or a change to CI. [Install Struo](#installation) or [connect your agent](/guide/harness), then run the same task twice to see what Struo reuses.

## Choose your path

::: cards
- player_track_next [Build an existing project](/guide/graph/ecosystems): See what Struo can reuse after you edit a file.

  Show me what Struo can reuse in this project. Check https://struo.run/docs-markdown/guide/graph/ecosystems for project support and https://struo.run/docs-markdown/reference/cli/build for build options. If Struo is missing, show me the installation steps from https://struo.run/docs-markdown/guide/getting-started. Inspect the build for side effects. In a disposable copy, run `struo build` before `struo query targets`. Some projects only reveal their targets after the first build. Build again unchanged, edit one source file and rebuild. Compare what ran each time. If there's a safe local test target, run it twice and report whether the second run reused the result. Stop if the project needs new configuration or a build or test fails, and explain why.

- file_text [Cache a script](/guide/scripted/): Restore files the script already produced instead of running it again.

  Find a local script that's safe both to repeat and to skip. If several qualify, ask which one to cache. If none do, tell me why. In a disposable copy, declare its inputs, outputs and tools using https://struo.run/docs-markdown/reference/prelude/script_file. Follow https://struo.run/docs-markdown/reference/checks to verify that a second run restores a missing output and changing an input updates it. Show me the diff and the results. Keep the work local.

- users [Share results with CI](/guide/ci): Reuse work from a trusted build on a different computer.

  Read https://struo.run/docs-markdown/guide/getting-started and https://struo.run/docs-markdown/guide/ci. Ask which infrastructure provider to use. Draft local changes so trusted builds publish results and pull requests only read them. Use secret names, never values. Show me how to verify reuse on a fresh machine. Don't provision resources, push changes or start CI.

- checkup_list [Select tests for a change](/guide/graph/test-selection): See which tests depend on the files you edited.

  Read https://struo.run/docs-markdown/guide/getting-started and https://struo.run/docs-markdown/guide/graph/test-selection. Compare the full test set with the selection for a change to one component and a change to a shared file. Show which tests each change selects and flag any omissions. Leave CI unchanged.

- message_circle [Connect a coding agent](/guide/harness): Give your agent access to the same project information you use.

  Read https://struo.run/docs-markdown/guide/getting-started and https://struo.run/docs-markdown/guide/harness. Show me the read-only configuration for connecting this agent to Struo in this project. Ask before changing settings or granting execution access. After connection, list targets through Struo's MCP tools to verify access. If a restart is required, explain how to resume.

- reload [Automate a workflow](/guide/loops): Decide which steps to repeat and when to stop.

  Read https://struo.run/docs-markdown/guide/getting-started and https://struo.run/docs-markdown/guide/loops. Ask which steps to automate, what counts as success and where a person should decide. Draft a loop using this project's actual targets. Show how to check each outcome. Ask before committing or running the loop, and leave human decisions to me.
:::

<!-- reference -->

## Installation

Run `struo --version` to check for an existing installation. If it's missing,
choose the `struo` archive for your operating system and processor from the
[latest release](https://github.com/tuist/struo/releases/latest). Verify it
against the matching `.sha256` file, extract the executable and put it in a
directory on your `PATH`. Ask before changing a shared installation.

## Check the result

Run `struo build` twice from the project root. Compare the work that ran on each
build, then change one input in a disposable copy and check which work runs
again. For tests, choose a target from `struo test` and compare the `cache`
field from two runs of `struo --format json test <target>`.

To check shared caching, compare the first build of the same commit on two
machines with empty local caches. Look for work that ran on the first machine
and came from the shared cache on the second. A local hit alone proves nothing.

For test selection in CI, fetch enough Git history to compare with the base
branch. Stop if the comparison fails. An empty list of changes can run the
whole suite. Keep the full suite on the main branch.

## Next steps

- [Key Concepts](/guide/concepts): understand why a task ran again.
- [Language](/guide/language): describe what Struo can't read from your project.
- [Infrastructure](/guide/infrastructure/): compare providers.
