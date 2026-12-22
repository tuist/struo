---
title: Errors that say what to do next
date: 2026-12-22
---

Struo now tells you more when something goes wrong, and repeats itself less.

- **Failed tests show their message.** `struo test` prints each failed test with
  what it reported, instead of the command that ran it.
- **`struo run` prints what the program printed.** Before, the output was only in
  a log file. When a program fails, its output is part of the error. JSON output
  is unchanged.
- **A misspelled name gets a suggestion.** This covers targets, target kinds,
  attributes, and `# struo` lines in scripts.
- **A target that can't build says why.** You see the reason and not a traceback
  through Struo's own files.
- **A missing script input names the line that lists it.** The same goes for a
  script in `needs`.
- **An empty directory is explained.** `struo build`, `struo test`, and
  `struo lint` say that they found no project, and where to go from there.
- **`struo query script` shows every line it read,** including `env`, `needs`,
  `tool`, `fingerprint`, and `cwd`.

Shell scripts now run in a project with a `mise.toml`. Struo used to ask mise for
`bash` or `sh`, which mise doesn't have, and stopped. It uses the shell on your
computer instead.

`struo query example` prints the files of the example, and
`struo query validate-workspace` prints how to repair each problem.

Agents connected through MCP can now list targets in a project that has no
`struo.toml`, such as a Cargo workspace. That call used to fail.

Errors also appear once instead of twice. If you search Struo's error output for
`session failed`, look for the message itself, or read the session log, which
still has that line.
