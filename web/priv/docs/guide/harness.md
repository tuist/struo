# Connect your agent

A coding agent changes your code, then has to find out whether the change is good. If it can ask Struo, it doesn't have to guess which commands your project uses or read through a log to see what failed. It gets the same targets, tests and saved results you have.

Struo speaks the [Model Context Protocol](https://modelcontextprotocol.io/) (MCP), which most coding agents use to reach other tools. Paste this prompt and your agent does the setup:

::: prompt [MCP reference](/reference/mcp/)
Connect this project to Struo through MCP. If Struo isn't connected, configure `struo mcp` without a project path or `--allow-run`. Start the server in the project root. Preserve existing servers and approvals. Ask before changing global settings. Use the setup your own harness documents for a local MCP server. For installation see https://struo.run/docs-markdown/guide/getting-started#installation.

If my app needs approval before it shows Struo's tools, show me the server command and where to approve it. Wait for me to approve it, then check that the tools appear.

Call `struo_query_workspace` through MCP. If the root differs from this project, stop and tell me both paths. Ask before pinning a path with `--workspace` in project-local settings. If I need to restart my client, tell me how to resume the check. Once the root matches, tell me what Struo recognized and report any loading errors. Don't build, test, or edit project files beyond the local connection settings.
:::

## Set it up yourself

With [Struo installed](/guide/getting-started#installation), add a local MCP server to your agent, in the way its own documentation describes. The command is:

```sh
struo mcp
```

It has to start in the root of your project, because that directory is the project it answers questions about. If your agent starts it somewhere else, give it the path with `struo mcp --workspace /path/to/project`.

To check the connection, ask your agent which project Struo sees. It should call `struo_query_workspace` and name the right directory.

## Decide what it may do

As set up above, the agent can read but not change or run anything. It sees your targets, the settings behind them and what ran before.

To let it edit `struo.star` and build, test and run targets, start the server with `struo mcp --allow-run`. Your agent may still ask you before each call, depending on its own settings.

## Ask it for something

The server tells the agent how to use its tools, so ask in your own words:

- "Which tests does this change affect?"
- "Fix the failing parser test, and check it with Struo."
- "Run our pytest and Vitest suites through Struo."
- "Cache our code generation script."
- "Why did the app build again?"

The first and last work with read-only access. The others need `--allow-run`.

When the agent says it's done, look for the result of a test or build that ran after its last edit. An older record describes older code, and [what ran](/guide/memory/evidence) shows you which is which.

## Make it a habit

Agents fall back on commands they know, such as `npm test`. If yours does, add a few lines to the instructions file it reads, such as `AGENTS.md`:

```md
Build and test with Struo. `struo query targets` lists the targets; some projects
need a first `struo build` before it is complete. Test one target with
`struo test <target>`, or what a change affects with
`struo test --changed-path <path>`, repeated for each changed file.
```

These are commands for the terminal, so they also work for an agent without MCP.

## Read next

- [Agents in Loops](/guide/loops/agents): have Struo run the agent, test its work and decide whether it tries again.
- [CI](/guide/ci#share-a-cache): let agents on different computers reuse each other's results.
- [MCP reference](/reference/mcp): the protocol, the errors and [every tool](/reference/mcp/tools).
