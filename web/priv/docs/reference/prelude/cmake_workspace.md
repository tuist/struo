# `cmake_workspace`

A `cmake_workspace` imports a saved description of a CMake project, so that queries can show its
targets without running CMake. Declare one beside a
[`cmake_project`](/reference/prelude/cmake_project), which does the building, when you check
that description into your repository.
[`cmake_native_workspace`](/reference/prelude/cmake_native_workspace) needs no saved description.

## Example

```starlark
cmake_workspace(
    name = "CMakeGraph",
    srcs = ["CMakeLists.txt", "cmake-snapshot.json"],
    snapshot = "cmake-snapshot.json",
    resolver_inputs = ["CMakeLists.txt", "cmake-snapshot.json"],
    generator = "Ninja",
    build_type = "Release",
    exports = ["greeting"],
)
```

Print the complete starter, with its source files:

```sh
struo query example cmake_workspace cmake-project-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `snapshot` | string | yes |  | The saved description, relative to the package |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | The saved description and every configuration file it was made from |
| `source_dir` | string | no | `.` | Source directory the description was made for |
| `generator` | string | no | `Ninja` | CMake generator it was made with |
| `build_type` | string | no | `Debug` | Build type it was made with |
| `exports` | list&lt;string&gt; | no | snapshot exports | Native CMake names or generated Struo names to expose |
| `_cmake_resolved` | bool | set by Struo | `false` | Whether the snapshot was imported |
| `_cmake_snapshot_fingerprint` | string | set by Struo | empty | Fingerprint of the snapshot |
| `_cmake_exports` | list&lt;string&gt; | set by Struo | `[]` | Targets chosen with `exports` |

Don't set the attributes that start with an underscore.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cmake_target` | Set by Struo to the targets in the snapshot |

## Providers and verbs

The target emits `cmake_workspace` with the fingerprint of the snapshot, the chosen exports, and
the imported targets. It has no verb.

## The snapshot

The snapshot comes from CMake's
[File API](https://cmake.org/cmake/help/latest/manual/cmake-file-api.7.html) and records the exact
text of the configuration files and the settings above. Struo compares both when it loads the
graph and rejects the snapshot when one of them changed. It then creates one
[`cmake_target`](/reference/prelude/cmake_target) for each selected target and everything that
target uses. The [CMake page](/guide/graph/cmake) shows how to make a new snapshot.
