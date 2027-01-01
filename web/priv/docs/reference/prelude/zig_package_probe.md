# `zig_package_probe`

A `zig_package_probe` fetches one Zig source to find out its hash.
[`zig_dependency_update`](/reference/prelude/zig_dependency_update) creates one for each URL it
updates. You don't usually declare it yourself.

## Example

```starlark
zig_package_probe(
    name = "probe",
    srcs = ["source/**/*"],
    url = "file:source",
)
```

Print the complete starter, with its source files:

```sh
struo query example zig_package_probe zig-package-probe
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL, or path of a local archive or directory. List local files in `srcs` too |
| `zig` | string | no | `zig` on `PATH` | Zig command |

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

The result is `fetch/build.zig.zon`, a manifest with the source's URL and hash under the name
`source`.

## Details

Struo runs `zig fetch --save=source` in an empty project with its own cache. For a Git URL, the
result names the exact commit. Zig does not follow the source's own dependencies. The target is
never cached, because nothing vouches for the source yet, and it does not provide the package. A
build with the hash fetches the package again through
[`zig_package_source`](/reference/prelude/zig_package_source).

A directory works here, but a manifest cannot name one as a `url`. Use a `path` dependency for a
directory.
