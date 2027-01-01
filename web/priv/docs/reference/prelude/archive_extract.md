# `archive_extract`

An `archive_extract` unpacks a ZIP archive from your repository into a directory that other
targets read. Declare one when the archive is checked in. For an archive on a server, use
[`archive_download`](/reference/prelude/archive_download).

## Example

```starlark
archive_extract(
    name = "local-archive",
    srcs = ["dependency.zip"],
    source = "dependency.zip",
)
```

Print the complete starter, with its source files:

```sh
struo query example archive_extract archive-extract-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `source` | string | yes |  | Package-relative ZIP archive |

`source` doesn't accept `select()`. List the archive in `srcs` too, so that Struo unpacks it
again when it changes.

## Providers and verbs

The target emits the `artifact` provider with an `artifact_root` directory and
exposes `build` with the `default` and `artifact` output groups. Targets that depend on this
one can read the unpacked files.
