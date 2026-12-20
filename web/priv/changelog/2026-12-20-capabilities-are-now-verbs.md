---
title: Target capabilities are now called verbs
date: 2026-12-20
---

What you ask of a target, such as `build`, `test`, `run`, or `lint`, is now
called a verb. A target kind declares them with
`target_kind(verbs = [verb("build", ["default"])])`, reads the active one from
`ctx["verb"]`, and `struo query verbs <target>` lists what a target supports.
Triggers name it with `"verb": "test"`, the MCP tool is `struo_query_verbs`,
and graph queries match `(v:Verb)`.

JSON output from the CLI and MCP tools now uses `verb` and `verbs` where it
used `capability` and `capabilities`. Everything you write keeps working with
the old names: `capability(...)`, `capabilities = [...]`,
`enables_capability`, `default_capability`, `ctx["capability"]`, trigger
`capability` fields, `struo query capabilities`, `--capability`, the
`struo_query_capabilities` tool, and `(c:Capability)` in graph queries.

Infrastructure providers still list their capabilities, such as shared cache
and remote execution; that word keeps its meaning there.
