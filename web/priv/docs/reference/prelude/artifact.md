# `artifact`

An `artifact` packs files you choose into a ZIP archive that Struo can publish and that other
programs know how to use. Declare one for output that no other kind packages, such as a
static site or a data file. Applications package themselves:
[`apple_application`](/reference/prelude/apple_application) and
[`android_binary`](/reference/prelude/android_binary) have their own `artifact` verb.

## Example

```starlark
artifact(
    name = "site",
    srcs = ["public/**/*"],
    interfaces = {
        "dev.struo.static-http.v1": {"payload": "content", "spec": {"index": "index.html", "root": "public"}},
    },
)
```

Print a complete starter, with its source files:

```sh
struo query example artifact artifact-static-site
struo query example artifact artifact-download
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `interfaces` | map&lt;string, any&gt; | no | `{}` | What a consumer can do with the archive, by the versioned name of a contract. Each entry sets `payload` to `"content"`, the archive, and `spec` to the values that contract asks for |
| `selectors` | map&lt;string, string&gt; | no | `{}` | Facts that tell variants of the artifact apart, such as the platform |
| `file_mode` | int | no | `420` | UNIX permissions of the files, as a decimal number. `420` is `0644`, and `493` is `0755`, for programs |

None of these attributes accepts `select()`. `srcs` has to match at least one file.

## Providers and verbs

The target emits `struo_artifact_info` with one member named `product`, whatever the name of
the target is. Both verbs, `build` and `artifact`, have the `default` and `artifact` output
groups and write `.struo/out/<target>/artifact.zip`. The same files always give the same
archive.

A symbolic link stays a link in the archive. Add what it points to in `srcs` when the
artifact needs that content.

[Artifacts](/guide/infrastructure/artifacts) explains how to publish an artifact and what its
consumers do.
