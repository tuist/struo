# `bazel_repository_content`

A `bazel_repository_content` downloads one file with a known checksum and stores it in the
layout of Bazel's repository cache. Struo creates these targets for the files a
[`bazel_workspace`](/reference/prelude/bazel_workspace) needs. You don't declare them
yourself. It doesn't unpack the file or run repository rules.

To see one on its own, print its starter:

```sh
struo query example bazel_repository_content bazel-repository-content
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `urls` | list&lt;string&gt; | yes |  | URLs to try, in order. They are not part of the cache key. |
| `algorithm` | string | yes |  | Checksum algorithm: `sha1`, `sha256`, `sha384`, or `sha512`. |
| `digest` | string | yes |  | Expected checksum, in hexadecimal. |
| `canonical_ids` | list&lt;string&gt; | no | `[]` | Canonical IDs, in Bazel's sense, that may reuse the file. |

## Providers and verbs

The target emits `artifact` and `bazel_repository_content`. Its verb is `build`, with the
`default` and `artifact` output groups.
