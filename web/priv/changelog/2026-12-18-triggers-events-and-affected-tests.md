---
title: Triggers react to pull requests, schedules, and the tests a change affects
date: 2026-12-18
---

Triggers in `struo.star` now cover more of what CI pipelines did. Besides
`vcs.ref_changed`, a trigger can react to `vcs.change_proposed` for pull and
merge requests, `schedule`, and `manual`. These events name no CI service or
forge; an adapter translates its service's events into them.

`refs` accepts patterns such as `refs/heads/release/*` and `refs/tags/**`.
An invocation can set `affected = True` with the `test` capability to run only
the tests the change from the event's `base` to its `revision` reaches through
declared inputs and dependencies. Without a `base`, every test runs.

A [GitHub Actions workflow](/docs/guide/infrastructure/triggers/ci#github-actions) maps
pushes, pull requests, schedules, and manual runs to these events and runs one
job per matching trigger, so adding or changing a trigger never edits the
workflow. The Buildkite example now matches ref patterns too.
