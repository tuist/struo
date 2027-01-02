# `oci_pull`

An `oci_pull` downloads an image from a registry by its digest. Declare one for a base image. It
needs `crane`, not Docker.

## Example

```starlark
github_release(name = "crane", repository = "google/go-containerregistry")

oci_pull(
    name = "alpine",
    digest = "sha256:25109184c71bdad752c8312a8623239686a9a2071e8825f20acb8f2198c3f659",
    image = "docker.io/library/alpine",
    tools = ["./crane"],
)
```

Run `struo lock` once to pin `crane`, then `struo build alpine`.

Print the complete starter, with its source files:

```sh
struo query example oci_pull oci-pull-and-extend
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `image` | string | yes |  | Registry and repository without tag or digest, such as `gcr.io/distroless/static` |
| `digest` | string | yes |  | Digest of the image or index, as `sha256:` and 64 hexadecimal characters |
| `platform` | string | no | `linux` on this computer's architecture | Platform to keep from an index, as `os/architecture` or `os/architecture/variant`, or `all` |
| `insecure` | bool | no | `false` | Allow a registry without TLS |
| `tools` | list&lt;string&gt; | no | `[]` | Targets that provide the programs this target runs. A program that none provides comes from this computer |

A tag is not enough, because a registry can move it to another image without a change in your
files.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `tools` | `artifact` | The targets named in `tools`, such as a [`github_release`](/reference/prelude/github_release) |

## Providers and verbs

The target emits `container_image` and `oci_pull`.

| Verb | Output groups |
| --- | --- |
| `build` | `layout`, `archive` |

Use it as the `base` of an [`oci_image`](/reference/prelude/oci_image), or as an `images`
dependency of a [`dockerfile_image`](/reference/prelude/dockerfile_image). See
[Container images](/guide/graph/containers) for registries that need a login.
