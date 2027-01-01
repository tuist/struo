# `oci_layer`

An `oci_layer` packs programs and files into one layer of a container image. Declare one for the
files you want in an image, and list it in the `layers` of an
[`oci_image`](/reference/prelude/oci_image).

## Example

```starlark
oci_layer(
    name = "hello_layer",
    srcs = ["config/**/*"],
    dependencies = {"programs": ["hello"]},
)
```

This puts the program `hello` in `/usr/local/bin` and the files in `/app`. Files from `srcs` keep
only their names: `config/web/app.toml` becomes `/app/app.toml`. Two files with the same name
fail.

Print the complete starter, with its source files:

```sh
struo query example oci_layer oci-image-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `archive` | string | no |  | Package-relative uncompressed tar file to use as the layer, instead of packing files |
| `annotations` | map&lt;string,string&gt; | no | `{}` | Annotations of the layer in the image manifest |
| `compress` | string | no | `none` | `none` or `gzip`. Registries store and transfer a `gzip` layer in less space |
| `symlinks` | map&lt;string,string&gt; | no | `{}` | Symbolic links to create, from the path of each link in the container to its destination |
| `os` | string | no |  | Operating system, for a layer from `archive` that fits only one |
| `architecture` | string | no |  | Architecture, for a layer from `archive` that fits only one |
| `variant` | string | no |  | Architecture variant |
| `program_dir` | string | no | `/usr/local/bin` | Container directory for programs |
| `data_dir` | string | no | `/app` | Container directory for source files and the files programs need at run time |
| `program_mode` | string | no | `0755` | Octal mode of programs |
| `file_mode` | string | no | `0644` | Octal mode of other files |
| `directory_mode` | string | no | `0755` | Octal mode of directories |
| `owner_id` | int | no | `0` | Owner ID of every file |
| `group_id` | int | no | `0` | Group ID of every file |
| `mtime` | int | no | `0` | Modification time of every file, in Unix seconds |

Modes, owners, and times are fixed, so the same files give the same layer on every computer.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `programs` | `struo_executable` | Native executables placed in program_dir. A pinned tool keeps its files together in data_dir, with links in program_dir. |

## Providers and verbs

The target emits `oci_layer`.

| Verb | Output groups |
| --- | --- |
| `build` | `blob`, `sha256` |

## Downloaded tools

A tool from [`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release) keeps its files together in `data_dir`, in a
directory named after its target. `program_dir` gets a link to each of its `executables`. Every
file of the tool gets `program_mode`.

The layer holds the file for the platform that runs the build, so an image for another platform
needs a build there.
