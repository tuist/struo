---
title: Run remote builds from next to the workers
date: 2026-12-24
---

A remote build talks to its workers many times, and each trip costs more the further
away you are. Struo can now plan the build on an orchestrator, a small machine close
to the workers, while you keep working on your own computer:

```starlark
use_infrastructure(orchestrator = {"provider": "tuist"})
```

`struo build --remote` and `struo test --remote` then run from there. Struo sends the
files as they are on your disk, including uncommitted ones, and later runs send only
what changed. Output, exit codes and Ctrl-C work as before, and the outputs that
changed come back to `.struo/out`.

The orchestrator runs Linux. On a Mac, Struo downloads the matching Linux build of
its own release the first time and keeps it for later runs.

Add `--no-orchestrator` to run one build from your computer, and use
`struo exec --orchestrator` to run any other command on the same machine.

[Run Struo next to the workers](/guide/infrastructure/remote-execution#run-struo-next-to-the-workers)
explains what is sent and what stays on your computer. Tuist is the first provider.
