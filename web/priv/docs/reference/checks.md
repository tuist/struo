# Checks

Commands that find what a script or build forgot to declare. They suit a coding
agent, which can run them and fix what they find. To see one catch a mistake, try
[Find a missing input](/examples/missing-input).

## Find an input you forgot

Run the script with only its declared inputs. Replace `bash` in the examples
with the [interpreter named in the script](/reference/prelude/script_file#choose-the-interpreter).
For `#!/bin/sh`, use `/bin/sh`, including the path.

```sh
struo exec --sandbox inputs -- bash scripts/build.sh
```

Struo runs the script in a temporary directory that holds only those inputs. A
script that reads a project file you didn't list now fails:

```text
cat: b.txt: No such file or directory
struo: cache miss action=a532e876… exit=1
```

Add an `input` line for that file and run the check again. Results of the check
are saved separately, so your next normal run can still do the work once.
`struo build` and `struo test` accept `--sandbox inputs` too.

A pass is a good sign and not a guarantee. The check can't notice a file that the
script opens by its full path, a program installed on the computer, or something
it downloads. Node.js also still finds the project's `node_modules`, because it
searches parent directories. List your lockfile as an `input` to cover those
packages.

## Check repeated execution

Some commands write something different every time, for example because they
include the date. Run the work twice from scratch and compare:

::: code-group
```sh [Script]
struo exec --verify-reproducible --script -- bash scripts/build.sh
```

```sh [Target]
struo build --verify-reproducible app
```
:::

Struo copies your project, does the work twice without using saved results, and
compares the declared outputs. Your own files aren't replaced. Everything the
script or target depends on also runs twice, so avoid this check for work that
changes something outside the project.

The check passes when both runs succeed and their outputs are identical. If only
the printed text differs, Struo mentions it and still passes. For a script or
target without outputs, it compares the printed text.

A pass means these two runs agreed. Both ran on the same computer, so it can't
tell you whether another computer would produce the same files. It also can't
run scripts that use remote execution.

## Read a report again

When a check prints a verification ID, Struo has saved a report on your computer.
Pass that ID to [`struo query verification`](/reference/cli/query/verification)
to read the report again without repeating the work:

```sh
struo query verification <ID>
```

The files from both runs are in `.struo/verifications/<ID>/`, so you can compare
them yourself. They stay on your computer until you delete that directory, and
can contain source code or secrets the command printed.

## Run without network access

A script that downloads something can change without any input changing. Run it
with the network turned off to find out:

```sh
struo exec --network deny -- bash scripts/build.sh
```

You need macOS, or Linux 5.11 or later. Elsewhere, Struo stops with an error
instead of running the script with the network on.

This also applies to the scripts it `needs`. It can't be combined with
`fingerprint` or `tool` lines, so Struo stops with an error if the script has
one.

## Next steps

- [Script Inputs and Outputs](/guide/scripted/caching): declare what a check found.
- [Use Struo in CI](/guide/ci): share results you now trust.
- [Verification reports](/reference/mcp/#verification-reports): the report's
  fields, for tools that read it.
