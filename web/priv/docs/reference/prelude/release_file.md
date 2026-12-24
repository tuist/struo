# `release_file`

One file that a project publishes, unpacked so that `struo lock` can record its checksum
and the programs in it. `struo lock` generates it for a
[`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release) target, and builds never do.
You don't declare it.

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

Providers: `release_file`.

- `build`: no named output groups.
