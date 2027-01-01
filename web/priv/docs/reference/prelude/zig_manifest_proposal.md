# `zig_manifest_proposal`

A `zig_manifest_proposal` writes a proposed `build.zig.zon` and the instructions for applying
it. [`zig_dependency_update`](/reference/prelude/zig_dependency_update) creates one. You rarely
declare it yourself.

## Example

```starlark
zig_manifest_proposal(
    name = "proposal",
    destination = "build.zig.zon",
    proposed = ".{ .dependencies = .{ .local = .{ .path = \"local\" } } }",
    source = ".{ .dependencies = .{} }",
)
```

Print the complete starter, with its source files:

```sh
struo query example zig_manifest_proposal zig-manifest-proposal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `source` | string | yes |  | Current text of the manifest |
| `proposed` | string | yes |  | Proposed text |
| `destination` | string | yes |  | Workspace-relative path of the manifest |
| `reads` | list&lt;any&gt; | no | `[]` | Other files that must be unchanged when the proposal is applied |

Each entry of `reads` has a `path` and an `expected` value, which is
`{"kind": "sha256", "digest": "<SHA-256>"}` or `{"kind": "absent"}`. `zig_dependency_update`
lists the manifest and the root `struo.star`. When you declare a proposal by hand, list them
yourself.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `artifact` | Targets whose results the proposal is based on |

## Providers and verbs

The target emits `zig_manifest_proposal`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

The provider has the fields `proposed_manifest`, `transaction`, and `artifact_root`.

## Outputs

`proposed.zon` is the proposed manifest. `transaction.json` names the destination, the SHA-256
of the current text, and the BLAKE3 hash of the proposed text. Building the target changes none
of your files. [`struo edit sources`](/reference/cli/edit/sources) applies the proposal after
checking both.
