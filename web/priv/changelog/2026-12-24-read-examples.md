---
title: Read examples instead of copying them
date: 2026-12-24
---

`struo edit materialize-example` and its MCP tool, `struo_materialize_example`, are
gone. `struo query example <kind> <example>` still prints every file of an example,
and `struo_query_example` returns the same to an agent.

Agents did the same work without the copy. They read an example and write the target
for the files a project already has, instead of copying sample files and then
changing or deleting them. The guides now show the code of each example on the page,
so you can follow them without an agent too.

[Connect a Coding Agent](/guide/harness#tell-the-agent-when-to-use-it) has a few
lines for your `AGENTS.md` that tell an agent how to add a target.
