# `cmake_target`

A `cmake_target` describes one target of a CMake project, so that queries can show its sources,
dependencies, and settings. [`cmake_workspace`](/reference/prelude/cmake_workspace) creates
these targets, and [`cmake_native_workspace`](/reference/prelude/cmake_native_workspace) creates
them for interface libraries. You don't declare them yourself.

It builds nothing. To build the project, use
[`cmake_project`](/reference/prelude/cmake_project).

## Example

```sh
struo query targets --kind cmake_target
struo query target cmake-greeting
struo query 'MATCH (root:Target {id: "cmake-greeting"})-[:DEPENDS_ON*]->(dep:Target) RETURN dep.id, dep.kind'
```

See the [CMake page](/guide/graph/cmake) for the complete build and snapshot
workflow.

To see a project that leads to one, print its starter:

```sh
struo query example cmake_target cmake-project-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `cmake_name` | string | yes |  | Original configured CMake target name |
| `cmake_type` | string | yes |  | Configured CMake target type |
| `artifacts` | list&lt;string&gt; | no | `[]` | Configured artifact paths |
| `include_dirs` | list&lt;string&gt; | no | `[]` | Configured include directories |
| `compile_definitions` | list&lt;string&gt; | no | `[]` | Configured compile definitions |
| `snapshot_fingerprint` | string | yes |  | Fingerprint of the snapshot, the same on all its targets |
| `_cmake_resolved` | bool | no | `false` | Set by Struo. Without it the target is rejected |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cmake_target` | The CMake targets this one uses |

## Providers and verbs

The target emits `cmake_target` with its settings and dependencies. It has no verb.
