# `blood_packages`

Packages a Blood workspace takes from outside the project.

## Description

Downloads the packages in `package.lock` with `blood pkg fetch`, once for the whole
workspace. [`blood_workspace`](/reference/prelude/blood_workspace) creates it, so you don't declare it
yourself. It exists only when a package in the workspace has a
dependency from Blood's own repository or from Git.

Blood compares every package with the hash in `package.lock`, when it downloads it and
again when it compiles with it. The download uses `git` and doesn't have your
credentials, so packages have to be public. Struo never changes `package.lock`. Run
`blood pkg lock` when it is out of date.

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
