# Connect your agent

Find out which parts of your project Struo recognizes before you change your build. Open the project in your coding agent and paste the setup prompt below.

Your app may ask you to approve the Struo server before its tools appear. Check that the command runs `struo mcp` without `--allow-run` before you approve it.

::: cards setup
- message_circle [Connect with read-only access](/reference/mcp/): Your agent checks the project folder and reports what Struo found without running a build.

  Connect this project to Struo through MCP. If Struo isn't connected, configure `struo mcp` without a project path or `--allow-run`. Start the server in the project root. Ask which client I use if unclear. Preserve existing servers and approvals. Ask before changing global settings. For client setup see https://struo.run/docs-markdown/guide/harness and for installation see https://struo.run/docs-markdown/guide/getting-started#installation.

  If my app needs approval before it shows Struo's tools, show me the server command and where to approve it. Wait for me to approve it, then check that the tools appear.

  Call `struo_query_workspace` through MCP. If the root differs from this project, stop and tell me both paths. Ask before pinning a path with `--workspace` in project-local settings. If I need to restart my client, tell me how to resume the check. Once the root matches, tell me what Struo recognized and report any loading errors. Don't build, test, or edit project files beyond the local connection settings.
:::

<!-- reference -->

## Connect Struo

The Model Context Protocol (MCP) lets your agent ask Struo about your project. By default, `struo mcp` uses the directory where your client starts the server. If the client starts a server in each project root, you can use the same configuration across projects.

If needed, [install Struo](/guide/getting-started#installation). The Codex command adds a server to your user settings, so other projects can see it too.

::: code-group
```sh [Claude Code]
claude mcp add --scope local struo -- struo mcp
```

```sh [Codex]
codex mcp add struo -- struo mcp
```

```json [Configuration file]
{
  "mcpServers": {
    "struo": {
      "command": "struo",
      "args": ["mcp"]
    }
  }
}
```
:::

Make sure `struo` and the tool versions your project expects are available in the
agent's environment. Use the absolute path to `struo` if it isn't on that agent's
`PATH`.

Ask your agent to call `struo_query_workspace` and check the project path. The server keeps that directory until it exits. If the path is wrong, restart the server from the project root. If your client always starts it elsewhere, use `struo mcp --workspace /path/to/project` in that project's settings with the full path to the project.

## Decide what the agent may do

With `--allow-run`, the agent can edit `struo.star`, and build,
test, and run targets. Leave it out for an agent that should only look. It then
sees the project's targets, settings, and past results, and has no tools to
change or run anything.

Your agent also has its own approval settings and may ask you before each call.

## Tell the agent when to use it

Agents tend to fall back on commands they know, such as `npm test`. Add a few lines
to your `AGENTS.md` or `CLAUDE.md`:

```md
Build and test with Struo: `struo test <target>` runs one target and skips it when
nothing changed. Use `struo query targets` to find names.

To add a target, find its kind and the kind's examples with
`struo query target-kinds --query <tool>`. Read `struo query schema <kind>` and
`struo query example <kind> <example>`. Then edit `struo.star` for the files this
project has. The names and paths in an example are samples. Break something the
target should catch to confirm that it covers the right files, then undo it.

Struo has no kinds for linters. For one, or when no kind fits, write a kind in this
project, starting from `struo query module-contract`.
```

[What Agents Can Do](/guide/agent-playbook) has example requests and the steps an
agent follows for each. The agent can read that page too.

## Run headlessly with Codex and Claude

For an unattended connection check, allow the workspace query in your client's permission settings. Keep other approvals in place.

::: code-group
```sh [Claude Code]
claude -p \
  --mcp-config ./struo-server.json \
  --strict-mcp-config \
  'Call struo_query_workspace and report the project path and any loading errors.'
```

```sh [Codex]
codex exec \
  -C /path/to/project \
  -c 'mcp_servers.struo.command="struo"' \
  -c 'mcp_servers.struo.args=["mcp"]' \
  'Call struo_query_workspace and report the project path and any loading errors.'
```
:::

`struo-server.json` holds the configuration file shown above.

## Share results between agents

Agents on one computer already share a cache, even when each works in its own copy
of the repository. For agents on different computers, set up a
[shared cache](/guide/ci#share-a-cache).

## Next steps

- [What Agents Can Do](/guide/agent-playbook): tasks to give an agent.
- [Evidence](/guide/memory/evidence): check what an agent ran.
- [Memory Limits](/guide/local-execution/memory-limits): keep several agents from
  overloading one computer.
- [MCP reference](/reference/mcp/): every tool and its result.
