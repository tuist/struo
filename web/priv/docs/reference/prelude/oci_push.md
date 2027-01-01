# `oci_push`

An `oci_push` publishes an image or an index to a registry. Declare one for each repository you
publish to, and start it with `struo run`. It needs `crane`, not Docker.

## Example

```starlark
oci_push(
    name = "hello_push",
    dependencies = {"image": ["hello_image"]},
    remote_tags = ["latest"],
    repository = "registry.example.com/team/hello",
    tools = ["./crane"],
)
```

Log in to the registry first. Struo uses the credentials from your Docker configuration, so
never put them in `struo.star`.

```sh
struo run hello_push
```

Print the complete starter, with its source files:

```sh
struo query example oci_push oci-pull-and-extend
```

The starter pins `crane` with a `github_release`. Run `struo lock` in it once before you build.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `repository` | string | yes |  | Registry and repository to push to, without tag or digest |
| `remote_tags` | list&lt;string&gt; | no | `["latest"]` | Tags to update |
| `insecure` | bool | no | `false` | Allow a registry without TLS |
| `sign` | bool | no | `false` | Sign the published digest with `cosign` |
| `cosign_args` | list&lt;string&gt; | no | `[]` | More arguments for `cosign sign`, such as `--tlog-upload=false` |
| `cosign_key` | string | no |  | Key file or KMS address for `cosign`. Without one, signing is keyless. The password of a key comes from `COSIGN_PASSWORD` |
| `tools` | list&lt;string&gt; | no | `[]` | Targets that provide `crane` and `cosign`. A program that none provides comes from this computer |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `image` | `container_image` | The image or index whose layout is pushed |
| `tools` | `artifact` | The targets named in `tools`, such as a [`github_release`](/reference/prelude/github_release) |

## Providers and verbs

The target emits `oci_push`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `run` | none |

`build` builds the image. `run` uploads it and updates the tags, every time you run it. The
digest in the registry is the one you built.
