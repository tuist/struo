# `gradle_metadata_response`

A `gradle_metadata_response` holds what a Maven repository answered for one metadata file, such as a
POM. [`gradle_dependencies`](/reference/prelude/gradle_dependencies) creates these targets when it
reads metadata from repositories. You don't declare them yourself.

## Example

To see one on its own, print its starter:

```sh
struo query example gradle_metadata_response gradle-metadata-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL of the metadata file |
| `trust_identity` | string | yes |  | Identity of the verification settings. Answers aren't shared between different settings |
| `refresh_identity` | string | yes |  | Identity of this lookup. A new value asks the repository again |
| `cache_only` | bool | no | `False` | Use a saved answer only, and never contact the repository |

## Providers, verbs, and outputs

The target emits `gradle_metadata_response`. Its verb is `build`, with the `default` output group. It
writes a directory with the answer in `body` and its status in `response.json`. Struo records a 404 as
"not there" and stops at any other error. It checks the file against Gradle's verification settings
before it uses it.

An answer can have 4 MiB. The cache has to support
[retained answers](/reference/infrastructure/cache#retained-answers).
