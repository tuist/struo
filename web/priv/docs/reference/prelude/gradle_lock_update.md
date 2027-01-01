# `gradle_lock_update`

A `gradle_lock_update` proposes a new `gradle.lockfile`.
[`gradle_dependencies`](/reference/prelude/gradle_dependencies) creates it, named
`<owner>.lock-update`, when you set `lock_mode = "update"` and `lock_proposal = True`. You don't
declare it yourself. [Explicit lock updates](/reference/prelude/gradle_dependencies#explicit-lock-updates)
explains how to build and apply it.

## Example

Print a project that proposes a lockfile:

```sh
struo query example gradle_lock_update gradle-lock-update-minimal
```

## Attributes

Struo sets every attribute.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `destination` | string | yes |  | Path of the lockfile, relative to the workspace root |
| `previous` | string | no |  | Text of the current lockfile. Absent when there is none |
| `remove_configurations` | list&lt;string&gt; | no | `[]` | Configurations to remove from the lockfile |
| `verification_update` | map&lt;string,any&gt; | no | `{}` | The change to the verification file, when there is one |
| `reads` | list&lt;any&gt; | yes |  | The files the proposal was made from. It applies only while they stay the same |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `gradle_classpath` | The configurations to write |

## Providers, verbs, and outputs

The target emits no providers. Its verb is `build`, with the `default` output group. It writes
`gradle.lockfile` and `proposal.json` to its output directory, and never to your sources.
