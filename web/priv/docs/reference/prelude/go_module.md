# `go_module`

Represents one resolved Go module.

`go_dependencies` and [`go_workspace`](/reference/prelude/go_workspace)
generate these targets. A module comes from a vendor directory, from a local
replacement directory, or from a cacheable native download verified against
`go.sum` and, in workspace mode, `go.work.sum`. Workspace members are local
source dependencies. Downloads use the replacement module's identity when a versioned
`replace` directive applies. They remain visible through target,
dependency, and schema queries, but should not be declared manually.

## Attributes

| Attribute | Type | Required | Description |
| --- | --- | --- | --- |
| `go` | string | no | Override path to the Go command used for authenticated acquisition |
| `module_path` | string | yes | Canonical Go module path |
| `version` | string | no | Selected module version |
| `checksum` | string | no | Source checksum from a declared Go checksum file |
| `replacement_path` | string | no | Replacement module or local path |
| `replacement_version` | string | no | Replacement module version |
| `source_root` | string | yes | Package-relative vendored module directory |
| `packages` | list&lt;string&gt; | no | Vendored import paths owned by this module |
| `_go_locked` | bool | resolver-owned | Proves that `go_dependencies` generated the target |
| `_go_cache_module` | string | resolver-owned | Escaped `path@version` cache directory fetched and authenticated by native Go, then copied into `source_root` |
| `_go_sum_files` | list&lt;string&gt; | resolver-owned | Workspace-relative checksum files authenticating the fetch, including member sums and `go.work.sum` |
| `_go_checksums` | list&lt;string&gt; | resolver-owned | Authenticated checksum records acquired by an update operation before native files are published |
| `_go_source_files` | list&lt;string&gt; | resolver-owned | Workspace-relative files of a workspace member, vendored or locally replaced module found by native discovery |

## Providers and Verbs

The target emits `go_module` and exposes `build` with no output group. Its
provider includes the complete source tree as transitive build inputs. A
downloaded module also exports its separately authenticated cached manifest
as `manifest`, included in `transitive_sources`. Consumers use it for offline
native lookup even when graph pruning did not load that module's requirements.
The source archive's `go.mod` is not substituted for this authenticated
metadata response.
