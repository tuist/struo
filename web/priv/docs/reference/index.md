# Reference

Look up [commands](/reference/cli/), [manifest settings](/reference/manifest), [target kinds](/reference/prelude/) or [MCP tools](/reference/mcp/tools). For a walkthrough, start with the [guides](/guide) or [runnable examples](/examples).

## Search offline

Use [`struo query docs`](/reference/cli/query/docs) to search the documentation that came with your version of Struo, even outside a project:

```sh
struo query docs "CI build cache"
struo query docs --page guide/ci
```

Use a result's ID with `--page`. Keep the `#heading` to read one section, or leave it out to read the whole page. [Connect your agent](/guide/harness) to let it [search the same docs](/reference/mcp/#search-the-docs) or browse the [Markdown index](https://struo.run/llms.txt).

## Commands and configuration

| Page | What it lists |
| --- | --- |
| [Commands](/reference/cli/) | Every `struo` command, with its options. |
| [Global options](#global-options) | Settings you can pass before a command. |
| [Script headers](/reference/prelude/script_file#script-headers) | How to declare files, tools and other scripts in comments. |
| [Manifest](/reference/manifest) | Every setting of `struo.star`. |
| [Target Kinds](/reference/prelude/) | Every built-in kind, with its settings, outputs, and an example. |
| [Modules](/reference/modules/) | What you can use to write your own target kind. |
| [Model Context Protocol](/reference/mcp/) | The tools coding agents get, and their results. |
| [Cache operations](/reference/cache-cli) | How to read and write blobs and action results directly. |
| [Progress file](/reference/progress) | The file other programs read to follow a run. |
| [SDKs](/reference/sdk) | What every SDK shares: caches, memory limits, and error kinds. |

These pages are for people who connect their own service to Struo:

| Page | What it lists |
| --- | --- |
| [Building a provider](/reference/infrastructure/providers) | Where to start, and what each capability asks of your service. |
| [Remote cache contract](/reference/infrastructure/cache) | What a cache must store and return, and the protocols Struo speaks. |
| [Remote execution contract](/reference/infrastructure/execution) | How a service runs a command for Struo and returns its files. |
| [Artifacts contract](/reference/infrastructure/artifacts) | How finished builds are published and downloaded. |
| [Live runs contract](/reference/events) | The events Struo sends to a server while it runs. |

## Global options

Put global options before the command, as in `struo --memory-limit 2GiB build app`.
Use `struo COMMAND --help` for options specific to that command.

### Project and resources

- `-C`, `--directory DIR` sets the project root. Defaults to the current directory.
- `--memory-limit SIZE` sets the [local scheduling budget](/guide/local-execution/memory-limits). Defaults to two thirds of visible memory.
- `--cpu-limit COUNT` sets the number of local CPU slots, including nested test batches. Defaults to visible CPU capacity.

### Output and progress

- `--format FORMAT` selects `human` (default), `json` or `toon` for structured output.
- `-v`, `--verbose` increases log detail. Use `-v` for info, `-vv` for debug or `-vvv` for trace. `RUST_LOG` takes precedence.
- `-q`, `--quiet` hides human-readable progress and success summaries. Errors and structured output remain visible.
- `--color COLOR` selects `auto` (default), `always` or `never` for ANSI color.
- `--terminal-controls MODE` selects `auto` (default) or `never` for terminal status, links and synchronized redraws. This doesn't change color.
- `--sound` plays progress cues when an audio output device is available. Off by default.

### Command discovery

- `--list` lists available commands at the current level.
- `-h`, `--help` shows help.
- `-V`, `--version` prints the Struo version.
