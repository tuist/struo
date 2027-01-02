# `dart_binary`

`build` runs `dart compile exe` for the host and exposes the `binary` output
and `struo_executable` provider. `run` reuses the binary and always runs the
program. Arguments follow `--`.

The [pub workspace](/reference/prelude/pub_workspace) sets `entry` to a Dart
file under `bin/`, relative to the package directory `dir`. `deps` names the
locked dependency set. Use `struo query targets` to see the program names.

## Read next

- [Dart](/guide/graph/dart): build and run a program from an existing package.
- [`pub_workspace`](/reference/prelude/pub_workspace): the target that creates this one.
