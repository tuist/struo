# `oci_import`

An `oci_import` brings a container image archive made by another tool into the graph. Declare
one when something else builds the image and Struo should extend, load, or publish it.

## Example

```starlark
oci_import(
    name = "base",
    archive = "base.oci.tar",
)

oci_load(
    name = "base_load",
    dependencies = {"image": ["base"]},
)
```

Print the complete starter, with its source files:

```sh
struo query example oci_import oci-import
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `archive` | string | yes |  | Package-relative path of the image archive, as `.tar`, `.tar.gz`, or `.tgz` |

The archive must hold an OCI image layout. A tar file of a container's filesystem is not one.
Replacing the file rebuilds the targets that use it.

## Providers and verbs

The target emits `container_image` and `oci_import`.

| Verb | Output groups |
| --- | --- |
| `build` | `layout`, `archive` |

Use it as the `base` of an [`oci_image`](/reference/prelude/oci_image), or as the image of an
[`oci_load`](/reference/prelude/oci_load) or [`oci_push`](/reference/prelude/oci_push).
