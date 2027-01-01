# `dockerfile_image`

A `dockerfile_image` builds a Dockerfile and saves the result as an image archive. Struo finds
Dockerfiles on its own, so declare one to set options, or to put programs and images from other
targets into the build. To build an image without a Dockerfile, use
[`oci_image`](/reference/prelude/oci_image).

## Example

```starlark
dockerfile_image(
    name = "image",
    network = "none",
    pull = False,
    tag = "struo-instructions:latest",
)
```

Print a complete starter, with its source files:

```sh
struo query example dockerfile_image dockerfile-image-instructions
struo query example dockerfile_image dockerfile-image-minimal
struo query example dockerfile_image dockerfile-image-contexts
struo query example dockerfile_image dockerfile-image-layer-cache
```

Read [Container Images](/guide/graph/containers) for what you need to install and how to choose
an execution mode.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `execution_mode` | string | no | `auto` | `auto`, `instructions`, or `buildkit`. See [execution modes](#execution-modes) |
| `dockerfile` | string | no | `Dockerfile` | Path of the Dockerfile, relative to the package |
| `context` | string | no | `.` | Directory the Dockerfile copies files from, relative to the package |
| `target` | string | no | last stage | Build stage to export |
| `platform` | string | no |  | Platform to build for, such as `linux/arm64` |
| `format` | string | no | `docker` | Format of the archive: `docker` or `oci` |
| `tag` | string | no | `struo-` and the target's package and name, with `latest` | Name of the image |
| `tags` | list&lt;string&gt; | no | `[]` | More names for the image |
| `build_args` | map&lt;string, string&gt; | no | `{}` | Values for `ARG` instructions |
| `labels` | map&lt;string, string&gt; | no | `{}` | Labels of the image |
| `annotations` | map&lt;string, string&gt; | no | `{}` | Annotations of the image |
| `builder` | string | no |  | Docker Buildx builder to use |
| `no_cache` | bool | no | `false` | Build every layer again instead of reusing BuildKit's layer cache |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Set by Struo on a Dockerfile it found. Use `srcs` for the files of the context |
| `network` | string | no | `default` | Network for `RUN` instructions: `default`, `none`, or `host` |
| `pull` | bool | no | `true` | Check registries for newer base images before building |
| `context_names` | map&lt;string, string&gt; | no | `{}` | Target label of an `images` or `programs` dependency to the name the Dockerfile uses for it. The default is the last part of the label. A registry reference such as `alpine:3.23` replaces that image wherever the Dockerfile mentions it |
| `cacheable` | bool | no | `false` | Save the build result in the Struo cache. Requires `pull = False`, an explicit `platform`, and base images pinned by digest. In `buildkit` mode it also requires a `docker-container` or remote `builder` |
| `cache_from` | list&lt;string&gt; | no | `[]` | Registry image references to read BuildKit layer caches from, such as `registry.example.com/app:cache` |
| `cache_to` | list&lt;string&gt; | no | `[]` | Registry image references to write BuildKit layer caches to. Cannot be combined with `cacheable = True` |
| `export_cache` | bool | no | `false` | Save the image's layers so that other `dockerfile_image` targets can reuse them by listing this target in `caches` |
| `reproducible_layers` | bool | no | `false` | In instruction mode, set file times in each layer to `source_date_epoch`, so separate builds produce identical layers. Later instructions see those times, which can affect tools that compare them |
| `source_date_epoch` | int | no | `0` | Unix timestamp for the image creation time and, in whole-file builds, for file times in the layers. Set it here, because `SOURCE_DATE_EPOCH` in `build_args` is an error |

`platform`, `target`, `tag`, `build_args`, `labels`, and `annotations` accept `select()`.

`cache_to`, `export_cache`, and `caches` dependencies need a whole-file build.
With any of them, `auto` builds the whole file with BuildKit and `instructions`
fails.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `images` | `container_image` | Images the Dockerfile can name in `FROM` and `COPY --from` |
| `programs` | `struo_executable` | Programs the Dockerfile can copy with `COPY --from` |
| `caches` | `dockerfile_image` | Images with `export_cache = True` whose layers this build may reuse |

## Providers and verbs

The target emits `container_image` and `dockerfile_image`.

| Verb | Output groups |
| --- | --- |
| `build` | `archive`, `metadata`, `layer_cache`, `layout`, `plan` |
| `lint` | `sarif`, `results` |

## Execution modes

| Mode | What happens |
| --- | --- |
| `auto` | Struo runs each instruction on its own and saves a snapshot after it. When the Dockerfile or an option needs it, Struo builds the whole file with BuildKit instead |
| `instructions` | The same, but a Dockerfile that Struo can't run this way is an error |
| `buildkit` | Struo always builds the whole file with BuildKit |

Running instructions one by one has these requirements:

- Each external base image is named as `name@sha256:<digest>`, with the digest of an image for
  one platform and not of a multi-platform index.
- The platform is written out, in `FROM --platform=...` or in `platform` on the target.
- Base names in `FROM` use only global `ARG` values, without forms such as `${BASE:-scratch}`.

Struo reads the configuration of each base with `crane` and compares its operating system,
architecture, and variant. It also looks there for `ONBUILD` instructions. A tag that can move, a
missing platform, or a configuration it can't read or that doesn't match fails with
`dockerfile_base_config_unknown`, also in `auto` mode. Set `execution_mode = "buildkit"` to build
such a Dockerfile.

Loading the graph doesn't run Docker and doesn't look at base images. Queries therefore can't
show `ONBUILD` instructions or variables that come from a base image. When Struo can't tell which
files a `COPY` reads, the whole context counts as input.

## Dockerfiles Struo finds

A Dockerfile you didn't declare uses its own directory as the context, unless
[a Compose or Bake file names another one](/guide/graph/containers). Struo reads only those paths
from such files, and no services or build settings. It can't follow paths with variables,
inherited entries, inline Dockerfiles, or a matrix. One of these anywhere in the workspace fails
with `dockerfile_context_unsupported`, because Struo can't tell which Dockerfile it belongs to.
Declare the target with `dockerfile` and `context` to avoid the lookup.
