---
title: Run GitHub Actions workflows
date: 2026-12-24
---

Struo now reads the workflows in `.github/workflows` and adds each one, and each of its
jobs, to the graph, with nothing to declare. Describe an event in a JSON file, and Struo
runs what GitHub would run for it, on your computer:

```sh
struo run ci.yml --event event.json
```

Each job gets its own small virtual machine and no credentials. Matrices, job outputs,
artifacts, service containers, and JavaScript, composite and container actions work. Jobs
that need reusable workflows, deployments, macOS or Windows don't run yet; Struo says so
and fails their workflow. See
[`github_workflows`](/reference/prelude/github_workflows).
