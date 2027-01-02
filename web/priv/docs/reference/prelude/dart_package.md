# `dart_package`

`struo build greeting.check` runs `dart analyze` on the staged sources of
the `greeting` package. The [pub workspace](/reference/prelude/pub_workspace)
sets `dir` to the package directory and `deps` to the locked dependency set.
The check fails on analyzer errors and warnings. It doesn't produce a library
for linking. Dart compiles the program from the sources it imports.

## Read next

- [Dart](/guide/graph/dart): check an existing package.
- [`pub_workspace`](/reference/prelude/pub_workspace): the target that creates this one.
