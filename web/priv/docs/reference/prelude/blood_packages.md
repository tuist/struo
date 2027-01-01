# `blood_packages`

A `blood_packages` target downloads the packages in `package.lock` with `blood pkg fetch`, once
for the whole workspace. [`blood_workspace`](/reference/prelude/blood_workspace) creates it
when a package has a dependency from Blood's own repository or from Git. You don't declare it
yourself.

Blood compares every package with the hash in `package.lock`, when it downloads it and
again when it compiles with it. The download uses `git` and doesn't have your
credentials, so packages have to be public. Struo never changes `package.lock`. Run
`blood pkg lock` when it is out of date.

To see a project that leads to one, print its starter:

```sh
struo query example blood_packages blood-package-with-dependency
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `blood_toolchain`, `blood_packages` | The compiler, and packages from outside the project |

## Providers

The target emits `blood_packages`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
