# `bazel_module_metadata`

A `bazel_module_metadata` target holds what a registry says about one Bazel module, or the
final choice of modules. Struo creates these targets while it builds a
[`bazel_module_resolution`](/reference/prelude/bazel_module_resolution). You don't declare
them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example bazel_module_metadata bazel-module-resolution
```

## Attributes

Struo sets every attribute.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `_phase` | string | no | `"metadata"` | Step of the resolution. |
| `_native_source` | string | no | `""` | Path of a source tree. |
| `_native_source_host` | bool | no | `false` | Whether that tree is a tool on this computer. |
| `_native_repository` | string | no | `""` | Canonical name of the repository. |
| `_native_result_path` | string | no | `""` | Path of the checked result of a Bazel evaluation. |
| `_native_tool` | map&lt;string,string&gt; | no | `{}` | Paths of the pinned Bazel tools that evaluate it. |
| `_native_request` | map&lt;string,any&gt; | no | `{}` | What Bazel evaluates. Bazel never chooses the modules. |
| `_native_files` | map&lt;string,string&gt; | no | `{}` | Files of the main workspace that the evaluation reads, by destination. |
| `_native_trees` | map&lt;string,string&gt; | no | `{}` | Directories that other targets produced, by destination. |
| `_url` | string | no |  | URL of the metadata. |
| `_trust` | string | no |  | Which registry the metadata may come from. |
| `_selected` | map&lt;string,any&gt; | no | `{}` | The modules that were chosen. |
| `_lock` | string | no | `""` | Proposed `MODULE.bazel.lock`. |
| `_reads` | list&lt;any&gt; | no | `[]` | Content of the files the resolution read. |
| `_lock_path` | string | no | `""` | Workspace-relative native lock destination. |
| `_lock_expected` | map&lt;string,string&gt; | no | `{}` | The lockfile before the change, or that there was none. |
| `refresh_identity` | string | no | `"initial"` | Identity of this lookup, from `refresh_identity` of the resolution. |
| `cache_only` | bool | no | `false` | Use saved metadata only, from `cache_only` of the resolution. |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `artifact` | Files that the evaluation reads |

## Providers and verbs

The target emits `artifact` and `bazel_module_metadata`. Its verb is `build`, with the
`default` and `artifact` output groups.
