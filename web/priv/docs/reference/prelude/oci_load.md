# `oci_load`

An `oci_load` loads images that Struo built into Docker or Podman on your computer. Declare one
to try an image locally, and start it with `struo run`. It does not start a container or publish
anything.

## Example

```starlark
oci_load(
    name = "hello_load",
    dependencies = {"image": ["hello_image"]},
)
```

```sh
struo run hello_load
```

Print the complete starter, with its source files:

```sh
struo query example oci_load oci-pull-and-extend
```

The starter pins `crane` with a `github_release`. Run `struo lock` in it once before you build.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `daemon` | string | no | `docker` | `docker` or `podman`. It must be installed |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `image` | `container_image` | The images to load, in order |

## Providers and verbs

The target emits `oci_load`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `run` | none |

`build` builds the images. `run` loads them, every time you run it.
