# Memory limits

If builds slow down your computer, leave room for other programs by limiting how much work starts at once. By default, Struo plans for two thirds of the memory of your computer or container, and for all of its CPUs.

## Set a memory limit

Add `--memory-limit` to any command. This build plans for 2 GiB:

```sh
struo --memory-limit 2GiB build app
```

Use units such as `MiB` and `GiB`, or `MB` and `GB`. A plain number means bytes. The
option works before or after the command name.

A lower limit means fewer [actions](/guide/concepts#action) at the same time. If a build becomes too slow, raise
the limit in steps.

Struo decides from estimates. Each action has one, 250 MiB unless its
[target kind sets another](/reference/modules/actions#reserve-memory-and-cpu), and Struo starts another only when it fits. An action with an estimate above
the whole limit runs alone. A command can still use more memory than its estimate, so to
stop one at an exact size, use a container or an operating system limit and set
`--memory-limit` below it.

## Set a CPU limit

```sh
struo --cpu-limit 4 test app
```

This limits how many CPUs Struo plans for. A tool that starts its own threads can use
more, so also set the tool's own option when that matters.

## Run several builds on one machine

Each command has its own limits. Two builds started separately can together use twice
the amount, so give each one a smaller limit.

Commands that Struo starts inside a build, such as test workers, share the limit of the
command that started them.

Builds in different copies of a repository do share work. When two of them need the same
action at the same time, one runs it and the other uses the result.

## Read next

- [Remote execution](/guide/infrastructure/remote-execution): move heavy work to another
  computer.
- [Local cache](/guide/local-execution/local-cache): limit how much disk space Struo uses.
