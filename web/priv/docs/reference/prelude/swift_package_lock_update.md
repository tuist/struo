# `swift_package_lock_update`

A `swift_package_lock_update` proposes a `Package.resolved` by reading `Package.swift` as text,
without running Swift. Declare one to see which versions Struo would pin. The proposal is for
review only: Struo does not apply it.

## Example

```starlark
swift_package_lock_update(
    name = "lock-update",
    srcs = ["Package.*"],
)
```

Every `Package.swift` involved, including those of dependencies, must be simple enough to read
without running it. To change the lockfile itself, run `swift package resolve` or
`swift package update`.

Print the complete starter, with its source files:

```sh
struo query example swift_package_lock_update swift-package-static-lock-update
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `dependency_refresh_identity` | string | no | `initial` | Change it to look up versions, branches, and tags again instead of reusing saved results |
| `dependency_cache_only` | bool | no | `false` | Use only saved metadata and cached sources |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `swift_package_metadata` | Package metadata. Struo fills this in |

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

`Package.resolved` is the proposal, when the package has dependencies.
`publication-requirements.json` lists what would have to be checked before anyone could apply
it.
