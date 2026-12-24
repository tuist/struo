# Connect a Coding Agent

Give Codex, Claude Code, or another agent direct access to Struo, so it can ask
what your project contains, build and test exactly one part, and reuse the work
you and other agents already finished.

An agent can use the `struo` command like you do. Connecting it through the
[Model Context Protocol](https://modelcontextprotocol.io/) (MCP), a standard way
to give agents tools, adds three things: it finds Struo's commands by itself, it
gets results as data, and you decide whether it may change anything.

## Connect Struo

Use the full path of your project in place of `/path/to/project`:

::: code-group
```sh [Claude Code]
claude mcp add --scope local struo -- mise -C /path/to/project exec -- \
  struo mcp --workspace /path/to/project --allow-run
```

```sh [Codex]
codex mcp add struo -- mise -C /path/to/project exec -- \
  struo mcp --workspace /path/to/project --allow-run
```

```json [Configuration file]
{
  "mcpServers": {
    "struo": {
      "command": "mise",
      "args": [
        "-C", "/path/to/project", "exec", "--",
        "struo", "mcp", "--workspace", "/path/to/project", "--allow-run"
      ]
    }
  }
}
```
:::

Starting Struo through `mise exec` gives the agent the tool versions your project
pins. If you installed Struo another way, start `struo mcp` directly.

To check the connection, ask the agent: "Use Struo to list the targets in this
project." It should answer with the names that `struo query targets` prints.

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

Without a person to approve each call, the agent needs permission up front. The
options below turn off all approvals. Use them only in a disposable environment,
such as a container, with a project you trust:

::: code-group
```sh [Claude Code]
claude -p \
  --dangerously-skip-permissions \
  --mcp-config ./struo-server.json \
  --strict-mcp-config \
  'Use Struo to build this project and fix what fails.'
```

```sh [Codex]
codex exec \
  --dangerously-bypass-approvals-and-sandbox \
  -C /path/to/project \
  -c 'mcp_servers.struo.command="mise"' \
  -c 'mcp_servers.struo.args=["exec","--","struo","mcp","--workspace","/path/to/project","--allow-run"]' \
  'Use Struo to build this project and fix what fails.'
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
