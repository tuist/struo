# `archive_download`

An `archive_download` downloads a ZIP archive, checks it against a checksum you give, and
unpacks it into a directory that other targets read. Declare one for a prebuilt library or
data set that isn't in your repository. For a program, use
[`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release).

## Example

```starlark
archive_download(
    name = "VendorArchive",
    url = "https://example.com/Vendor.zip",
    sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
)
```

Print the complete starter, with its source files:

```sh
struo query example archive_download archive-download-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL of the ZIP archive |
| `sha256` | string | yes |  | SHA-256 checksum of the archive, as 64 hexadecimal characters |
| `authorization_env` | string | no |  | Name of the environment variable that holds the value of the `Authorization` header |

None of these attributes accepts `select()`.

`url` must point to a ZIP archive. For a ZIP archive that is already in the
workspace, use [`archive_extract`](/reference/prelude/archive_extract). An archive
with entries that would be written outside the output directory is rejected.

Prefer a file that the publisher uploaded over an archive that a code host makes from a
commit. GitHub, for example, puts the repository's name inside those archives, so renaming
the repository changes the checksum.

## Providers and verbs

The target emits `artifact` and exposes `build` with the `default` and `artifact` output
groups. Targets such as
[`apple_xcframework_import`](/reference/prelude/apple_xcframework_import) accept it in
`deps` and read the unpacked files.

## Caching and credentials

The URL and the checksum identify the download. When the result is in the cache, Struo
restores the directory without downloading the archive again.

Set `authorization_env` only when the server asks for credentials. Struo reads the variable
while it downloads and never stores its value in the graph, the cache, or the logs.
