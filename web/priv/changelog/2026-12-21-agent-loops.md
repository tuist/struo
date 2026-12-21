---
title: Agent loops let agents change code under your rules
date: 2026-12-21
---

A `loop` target lists the steps that turn an issue into a merged change: an
agent edits the code, Struo builds and tests the agent's commit, another agent
reviews it, and `require` sends the run back with reasons until every check
passes. Only then does the loop open a pull request, and it merges only the
commit a person approved. `struo run loops/fix-issue --input issue=@issue.json`
starts or continues a run.

Builds and tests in a loop are ordinary actions, so a second round reruns only
what the agent's fix could reach and restores the rest from the cache.
Results at an agent's commits stay with the run and never reach your shared
cache. Agents work in a sandbox and reach model services through a proxy that
adds credentials on the way out, so they never see secrets, and every secret
read and request is recorded per step.

`require(granted("send-code-to-claude", by = "maintainers"))` stops a run until
a person allows what the next steps can do. A server can also run loops:
`struo loop activation --publish` tells it which loops it may run,
`struo loop start` asks it for a run at a commit, and the run's steps, grants,
and access records show up on the server as they happen.

Read [Let Agents Change Code Under Your Rules](/docs/guide/loops) to write your
first loop.
