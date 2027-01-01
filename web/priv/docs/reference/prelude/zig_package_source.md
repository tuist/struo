# `zig_package_source`

A `zig_package_source` fetches one Zig package and checks its hash.
[`zig_dependencies`](/reference/prelude/zig_dependencies) creates one for each pinned package.
You don't usually declare it yourself.

## Example

```starlark
zig_package_source(
    name = "package",
    srcs = ["source/**/*"],
    hash = "leaf-1.0.0-LRlwXqAAAABG6OEiCLsOAqEXkehm32d8JdOM98D7m3w_",
    url = "file:source",
)
```

Print the complete starter, with its source files:

```sh
struo query example zig_package_source zig-package-source-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL, or path of a local archive or directory. List local files in `srcs` too |
| `hash` | string | yes |  | Expected Zig package hash |
| `zig` | string | no | `zig` on `PATH` | Zig command |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `sources` | `artifact` | Targets that provide a local archive |

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The package is in `fetch/zig-pkg/<hash>` in the target's output directory.

## Details

Struo runs `zig fetch` once in an empty project with its own cache. A package with another hash
fails and is not cached. Struo copies the inputs for this, because Zig's hash tells regular
files from links.

The target does not fetch the package's own dependencies, choose versions, or change the
project's `zig-pkg` directory or manifest. The cache key holds the URL, the hash, and the Zig
installation.
