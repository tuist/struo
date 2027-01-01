# `oci_image`

An `oci_image` builds a container image from layers, optionally on top of a base image. It needs
neither Docker nor a `Dockerfile`. Declare one when Struo builds the program you want to ship.
To build an existing `Dockerfile`, use
[`dockerfile_image`](/reference/prelude/dockerfile_image).

## Example

```starlark
oci_layer(
    name = "hello_layer",
    dependencies = {"programs": ["hello"]},
)

oci_image(
    name = "hello_image",
    dependencies = {"layers": ["hello_layer"]},
)
```

`hello` is a target that builds a program for Linux. See
[Container Images](/guide/graph/containers) for the whole project.

Print the complete starter, with its source files:

```sh
struo query example oci_image oci-image-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `os` | string | no | from the layers | Operating system of the image. Defaults to that of the program in the layers, or `linux` |
| `architecture` | string | no | from the layers | Architecture of the image. Defaults to that of the program in the layers, or this computer's |
| `variant` | string | no |  | Architecture variant, such as `v8` |
| `entrypoint` | list&lt;string&gt; | no | see description | Program and fixed arguments. Without a base, defaults to the only program in the layers. An empty list clears the base's |
| `cmd` | list&lt;string&gt; | no | the base's | Default arguments after the entrypoint. An empty list clears the base's, and so does setting `entrypoint` |
| `env` | map&lt;string,string&gt; | no | `{}` | Environment variables of the container |
| `user` | string | no | the base's | User that runs the program |
| `working_dir` | string | no | the base's | Working directory of the program |
| `stop_signal` | string | no | the base's | Signal that stops the container, such as `SIGINT` |
| `labels` | map&lt;string,string&gt; | no | `{}` | Labels in the image configuration |
| `annotations` | map&lt;string,string&gt; | no | `{}` | Annotations in the image manifest |
| `exposed_ports` | list&lt;string&gt; | no | `[]` | Ports the image exposes, such as `8080/tcp`, added to those of the base |
| `volumes` | list&lt;string&gt; | no | `[]` | Container paths declared as volumes |
| `author` | string | no |  | Author recorded in the configuration |
| `created` | string | no |  | Creation time in RFC 3339 format. Left out by default, so that the same inputs give the same image |
| `tag` | string | no | `<target name>:latest` | Image name in the archive |
| `tags` | list&lt;string&gt; | no | `[]` | More names for the same image |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `layers` | `oci_layer` | Ordered filesystem layers from base to top |
| `base` | `container_image` | Optional base image whose layers and configuration the new layers extend. It must export an image layout. |

Layers go from the bottom to the top of the image, and a file in a later layer hides the same
path in an earlier one. New layers are added to the base without repacking it.

## Providers and verbs

The target emits `container_image` and `oci_image`.

| Verb | Output groups |
| --- | --- |
| `build` | `archive`, `layout`, `descriptor`, `manifest`, `config` |

## Next steps

Load the image into Docker or Podman with [`oci_load`](/reference/prelude/oci_load), publish it
with [`oci_push`](/reference/prelude/oci_push), or combine images for several platforms with
[`oci_index`](/reference/prelude/oci_index).

A base image can contain `ONBUILD` instructions. Struo keeps them, but while it loads the graph
it may not know whether there are any. A
[`dockerfile_image`](/reference/prelude/dockerfile_image) built on such an image then has to use
BuildKit for the whole image.
