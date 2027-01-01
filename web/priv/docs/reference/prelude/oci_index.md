# `oci_index`

An `oci_index` combines images for several platforms under one name. A registry then gives each
computer the image that fits its operating system and architecture. Declare one when you publish
for more than one platform.

## Example

```starlark
oci_index(
    name = "hello_index",
    dependencies = {"images": ["hello_amd64", "hello_arm64"]},
    tag = "hello:latest",
)
```

`hello_amd64` and `hello_arm64` are [`oci_image`](/reference/prelude/oci_image) targets.

Print the complete starter, with its source files:

```sh
struo query example oci_index oci-pull-and-extend
```

The starter pins `crane` with a `github_release`. Run `struo lock` in it once before you build.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `annotations` | map&lt;string,string&gt; | no | `{}` | Annotations in the index |
| `tag` | string | no | `<target name>:latest` | Name of the index in the archive |
| `tags` | list&lt;string&gt; | no | `[]` | More names for the same index |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `images` | `container_image` | One image per platform. Each brings its own operating system, architecture, and variant |

## Providers and verbs

The target emits `container_image` and `oci_index`.

| Verb | Output groups |
| --- | --- |
| `build` | `archive`, `layout`, `descriptor` |

Publish the index with [`oci_push`](/reference/prelude/oci_push), which keeps its manifest
unchanged.
