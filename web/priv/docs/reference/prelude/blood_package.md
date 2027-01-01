# `blood_package`

A `blood_package` runs `blood check` on one package. It finds errors in types and ownership in
all of the package's code, including its tests and functions that no program uses.
[`blood_workspace`](/reference/prelude/blood_workspace) creates one for each package, named
`<package>.check`. You don't declare it yourself.

A check fails on an error in the package itself. Errors in a package it uses show up in
that package's own check, which runs at the same time.

To see a project that leads to one, print its starter:

```sh
struo query example blood_package blood-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Name in `package.blood` |
| `dir` | string | no | workspace root | Directory of the package |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Files in `srcs` that can't affect the result |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `blood_toolchain`, `blood_packages` | The compiler, and packages from outside the project |
| `checks` | `blood_package` | Checks of the packages it uses. They run at the same time |

## Providers

The target emits `blood_package`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
