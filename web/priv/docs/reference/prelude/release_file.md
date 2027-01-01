# `release_file`

A `release_file` downloads and unpacks one published file so that `struo lock` can record its
checksum and the programs in it. `struo lock` creates it for a
[`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release) target, and builds never do. You don't declare
it yourself.

Print a starter that shows one:

```sh
struo query example release_file github-release-lookup
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | Address of the file |
| `sha256` | string | no |  | Checksum that the project publishes. Without one, `struo lock` computes it |
| `integrity` | map&lt;string, string&gt; | no | `{}` | Published checksum to compare the file with while `struo lock` computes its own, by algorithm |
| `format` | string | no |  | Archive format, or empty for a program |
| `refresh` | string | yes |  | Identity of this lookup. A new one downloads a file without a checksum again |
| `authorization` | string | no |  | Authorization scheme and the environment variable that holds the token |

## Providers and verbs

The target emits `release_file`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
