# `bazel_resolved_graph`

A `bazel_resolved_graph` groups the targets Struo found in a Bazel workspace once the versions
of all its modules are known. [`bazel_workspace`](/reference/prelude/bazel_workspace) creates
it. You don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example bazel_resolved_graph bazel-workspace-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` | Set by Struo: the tests that `struo test` runs without a name. |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `bazel_target` | The targets of the workspace |

## Providers and verbs

The target emits `bazel_workspace` and `bazel_target`. Its verb is `build`, without named
output groups.
