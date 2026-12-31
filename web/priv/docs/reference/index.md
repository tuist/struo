# Reference

Look up a command or setting here, or search the docs that came with your installed version of Struo. Both commands work offline, even outside a project:

```sh
struo query docs "remote cache"
struo query docs --page guide/infrastructure
```

Use a result's ID with `--page`. Keep the `#heading` to read one section, or leave it out to read the whole page. [Connect your agent](/guide/harness) to let it [search the same docs](/reference/mcp/#search-the-docs) or browse the [Markdown index](https://struo.run/llms.txt).

| Page | What it lists |
| --- | --- |
| [Commands](/reference/cli/) | Every `struo` command, with its options. |
| [Manifest](/reference/manifest) | Every setting of `struo.star`. |
| [Target Kinds](/reference/prelude/) | Every built-in kind, with its settings, outputs, and an example. |
| [Modules](/reference/modules/) | What you can use to write your own target kind. |
| [Model Context Protocol](/reference/mcp/) | The tools coding agents get, and their results. |
| [Memory](/reference/memory/) | What Struo records about past work, and where. |
| [Cache CLI](/reference/cache-cli) | How to read and write blobs and action results directly. |
| [Checks](/reference/checks) | Commands that find what a script or build forgot to declare. |
| [Progress File](/reference/progress) | The file other programs read to follow a run. |
| [SDKs](/reference/sdk) | What every SDK shares: caches, memory limits, and error kinds. |

These pages are for people who connect their own service to Struo:

| Page | What it lists |
| --- | --- |
| [Infrastructure Provider Contracts](/reference/infrastructure/) | What a cache, execution, or artifact service must do. |
| [Live Run Event Protocol](/reference/events) | The events Struo sends to a server while it runs. |
