# Project Memory and Action Evidence

Struo remembers what it ran in a project. You or a coding agent can ask whether
something passed, whether it came from the cache, and whether a code review still
applies, without searching old terminal output.

## See what ran

After any `struo exec`, `struo run`, `struo build`, `struo test`, or `struo lint`:

```sh
struo query evidence
```

```text
evidence:
  site:build action_result passed cache=miss exit=0 action=84e28a9c…
  site:build action_result passed cache=hit exit=0 action=84e28a9c…
```

Each line is one evidence record: what ran, whether it passed, and whether the result
came from the [cache](/guide/concepts#cache). A record describes the files as they were at that time. To know
about your current files, run the command again.

Records stay in the project's `.struo/` directory, on your computer. Deleting that
directory deletes them.

## Next steps

- [Query Action Evidence](/guide/memory/evidence): compare two runs and find out what
  changed between them.
- [Know Whether a Review Still Applies](/guide/memory/reviews): record a review and
  see when a later change makes it out of date.
- [Connect a Coding Agent](/guide/harness): let a coding agent ask the same questions.
