# Container Images

If you have a `Dockerfile` at the root of your project, run `struo build image` to build it with Docker and Buildx. You don't need a separate Struo file.

If you just need to package a program you've built, you can create an image without Docker or a `Dockerfile`.

::: cards
- checkup_list [Build an image locally](/reference/prelude/dockerfile_image): Find the image file and check its details without publishing it.

  Help me build one container image locally with Struo. Read https://struo.run/docs-markdown/guide/graph/containers for the exact steps. Inspect the existing Dockerfile or native-image targets and check the tools required for that path.

  Review build commands for side effects before running them. Build the image, report the artifact path and available image metadata, and repeat the build to check what was reused. Do not load or run the image unless I approve it; report those checks as unverified if omitted.

  Keep changes local. Ask before downloading base images or tools. Do not publish an image, use registry credentials, deploy, push, or change shared infrastructure. Show the diff and build evidence.
:::

<!-- reference -->

## Prerequisites

What you need depends on what you do:

| To do this | You need |
| --- | --- |
| [Build a Dockerfile](#build-an-existing-dockerfile) | Docker with Buildx, running |
| [Build an image without a Dockerfile](#build-a-native-image) | No container tools |
| [Pin a base image](#pin-a-base-image) or [publish](#publish-an-image) | [`crane`](https://github.com/google/go-containerregistry/tree/main/cmd/crane), which Struo [downloads for you](#pin-a-base-image) |
| [Load an image](#load-an-image) | Docker or Podman |

## Start from an existing project

### Build an existing Dockerfile

From the directory that contains your `Dockerfile`, list what Struo found and build
it. You don't need a `struo.star`:

```sh
struo query targets
struo build image
```

```text
targets:
  image (dockerfile_image) [build, lint]
```

The [target](/guide/concepts#target) is always called `image`. If the `Dockerfile` is
in a subdirectory, [name it](/guide/graph/ecosystems#name-projects-in-subdirectories)
in `struo.star`, and put the path in front:

```starlark
workspace(projects = [".", "server"])
```

```sh
struo build server/image
```

`Dockerfile.web` and `web.Dockerfile` become `web_image`. `struo build` without a
name builds every image it finds, along with the rest of your project, so it needs
Docker too.

The result is an archive, `.struo/out/image/image.docker.tar`. Load it with
`docker image load --input` and that path. Struo runs the Dockerfile on every build
until you [turn on caching](#cache-dockerfile-builds).

### Check the Dockerfile

```sh
struo lint image
```

```text
struo: lint image complete, 0 errors, 1 warnings, 0 notes
Dockerfile:1: warning[mutable_base_image]: Base image is not pinned by digest: alpine:3.23 Pin the image to a digest for the selected platform; version tags can also change.
```

This doesn't need Docker. It warns about things that can change without a change
to your files, such as base images without a digest and package downloads. It also
reports `COPY` sources it can't find, which often means the build context is wrong.
A clean report doesn't prove that two builds give the same image.

The command fails when it finds a warning. Add `--fail-on error` to fail only on
errors.

### Configure an image target

Struo uses the Dockerfile's directory as the build context. If a Compose or Bake
file in the repository names another one, Struo uses that. When such a file uses
variables, includes, or inheritance, Struo can't tell the context and asks you to
declare it.

Declare the image in `struo.star` to choose the context yourself, or to set a
platform or tag:

```starlark
dockerfile_image(
    name = "server_image",
    dockerfile = "server/Dockerfile",
    context = ".",
    platform = "linux/arm64",
    tag = "service:latest",
)
```

```sh
struo build server_image
```

Both paths are relative to the directory you declare the target for. Use a context path without symbolic
links. Other common settings:

- `target` stops at one stage of the Dockerfile.
- `build_args` passes build arguments. Never put credentials there.
- `format = "oci"` writes an
  [Open Container Initiative archive](https://github.com/opencontainers/image-spec)
  instead of a Docker one.

## Declare targets

### Build a native image

You can put a program that Struo builds into an image without Docker or a
Dockerfile. This example packages a small Go program, so it needs Go. Save its two
files in an empty directory:

`main.go`:

```go
package main

import "fmt"

func main() {
	fmt.Println("hello from a Struo container")
}
```

`go.mod`:

```go
module example.com/struo-oci-image

go 1.26.0
```

Three targets do the work: `hello` builds the program, `hello_layer` puts it in a
layer, and `hello_image` makes the image. Declare them in `struo.star`:

```starlark
go_binary(
    name = "hello",
    srcs = ["main.go"],
    cgo = False,
    goos = "linux",
    strip = True,
)

oci_layer(
    name = "hello_layer",
    dependencies = {"programs": ["hello"]},
)

oci_image(
    name = "hello_image",
    dependencies = {"layers": ["hello_layer"]},
    tag = "struo-hello:latest",
)
```

Build the image:

```sh
struo build hello_image
```

```text
  ✓ hello                                                    built      5.0s
  ✓ hello_layer                                              built      72ms
  ✓ hello_image                                              built      130ms
```

The image is `.struo/out/hello_image/hello_image.oci.tar`. Build it again and Struo
reports a cache hit. If the build fails in a new checkout with `reading the size of
host file`, run `struo build hello_layer` first and build the image again.

A layer puts programs in `/usr/local/bin`, and files you list in `srcs` in `/app`.
When the image holds one program, that program is its entry point. The
[`oci_layer`](/reference/prelude/oci_layer) and
[`oci_image`](/reference/prelude/oci_image) references list settings such as
`entrypoint`, `env`, and `symlinks`.

### Add a downloaded tool

A layer can also hold a program from another project, pinned as in
[System dependencies](/guide/graph/system-dependencies):

```starlark
github_release(name = "jq", repository = "jqlang/jq")

oci_layer(name = "jq_layer", dependencies = {"programs": ["jq"]})
```

Run `struo lock`, and add `jq_layer` to the image's `layers`. The files of the tool go in
`/app/jq`, with a link to each of its programs in `/usr/local/bin`. The layer gets the
file for the computer that runs the build, so build a Linux image on Linux.

### Load an image

Add an `oci_load` target to `struo.star`, and run it to load the image into Docker:

```starlark
oci_load(name = "hello_load", dependencies = {"image": ["hello_image"]})
```

```sh
struo run hello_load
docker run --rm struo-hello:latest
```

For Podman, set `daemon = "podman"` on it. You can list several
images.

### Publish an image

```starlark
oci_push(
    name = "hello_push",
    dependencies = {"image": ["hello_image"]},
    repository = "registry.example.com/team/hello",
    remote_tags = ["latest"],
    tools = ["crane"],
)
```

`tools` names the target that provides `crane`, declared as for a
[base image](#pin-a-base-image).

```sh
struo run hello_push
```

Log in to the registry first, for example with `docker login` or
`crane auth login`. The published image has the same digest as the one you built.

Set `sign = true` to sign it with
[cosign](https://docs.sigstore.dev/cosign/signing/overview/). `cosign_key` names a
key, and without one cosign signs with your identity. To have Struo download cosign,
declare `github_release(name = "cosign", repository = "sigstore/cosign")` and add
`"cosign"` to `tools`. Use `insecure = true` only for a registry without TLS that you
trust.

### Combine platforms into one index

Build one image per platform, then combine them so that each computer pulls the
right one:

```starlark
oci_index(
    name = "server_index",
    dependencies = {"images": ["server_image_amd64", "server_image_arm64"]},
)
```

You can publish the index with `oci_push`, like an image. Each platform can appear
only once.

## Manage dependencies

### Pin a base image

`oci_pull` downloads an image by digest, so it can't change under you. It uses
`crane`, which the first line declares:

```starlark
github_release(name = "crane", repository = "google/go-containerregistry")

oci_pull(
    name = "alpine",
    image = "docker.io/library/alpine",
    digest = "sha256:25109184c71bdad752c8312a8623239686a9a2071e8825f20acb8f2198c3f659",
    tools = ["crane"],
)
```

Run `struo lock` to pin the version of `crane`, and commit the `struo.lock` directory.
Without `tools`, Struo uses the `crane` installed on your computer.

To build on top of it, add it to the image's dependencies:

```starlark
dependencies = {"base": ["alpine"], "layers": ["hello_layer"]},
```

The new image keeps the base's layers and environment. If you set `entrypoint`, the
base's `cmd` is cleared, as in a Dockerfile. The base and the image must be for the
same platform. Set `platform = "all"` on the `oci_pull` to use one base for several.

### Use other targets in a Dockerfile

A Dockerfile can use a pinned image and copy in a program Struo built:

```starlark
dockerfile_image(
    name = "server_image",
    dependencies = {"images": ["alpine"], "programs": ["server"]},
    context_names = {"alpine": "alpine:3.23"},
)
```

In the Dockerfile, `FROM alpine:3.23` now uses the pinned image, and
`COPY --from=server /server /usr/local/bin/server` copies the program from the
`server` target. Without `context_names`, use the target's name in the Dockerfile.

### Import an existing image archive

`oci_import` uses an image that another tool saved:

```starlark
oci_import(name = "base", archive = "images/base.oci.tar")
```

It reads `.tar`, `.tar.gz`, and `.tgz` files written by `docker save` in Docker 25
or later, `docker buildx build --output type=oci`, or `crane pull --format oci`.
Export archives from an older Docker again with one of these.

## Cache Dockerfile builds

### Cache individual instructions

By default Struo doesn't cache Dockerfile builds, because a Dockerfile can download
something different each time. If yours doesn't, turn caching on:

```starlark
cacheable = True,
pull = False,
platform = "linux/amd64",
```

Pin every base image by digest too, as in `FROM alpine@sha256:...`. Otherwise the
build fails, because Struo could give you an image with an outdated base. Leave
caching off when a `RUN` instruction downloads packages whose versions can change.

Struo then caches each instruction. Changing a file that you copy late in the
Dockerfile doesn't rerun the instructions before it. Name files in `COPY` instead
of using wildcards, because a wildcard makes the instruction depend on the whole
context.

If you change only the permissions of a directory, the instruction that copies it
doesn't run again. Set them with `COPY --chmod` or `RUN chmod`.

### Choose whole-file mode

Struo builds some Dockerfiles in one step instead of instruction by instruction.
Any change then rebuilds the whole file. This happens for heredocs, `ONBUILD`, a
`# syntax=` line, and expansions such as `${VAR:-default}`. `struo lint` tells you
when it applies and why.

Set `execution_mode` to choose yourself:

- `"instructions"` fails with the line number instead of switching.
- `"buildkit"` always builds the whole file. Use it when the build stops with
  `dockerfile_base_config_unknown`, which means Struo couldn't inspect a base
  image.

To use a base image that exists only in your local Docker, select Docker's built-in
builder and set `execution_mode = "buildkit"` and `pull = False`.

### Share BuildKit layer caches

In whole-file mode, BuildKit can reuse layers from an earlier build. Set
`export_cache = True` on one image, and list that image under
`caches` in the `dependencies` of another.

To share layers through a registry, set `cache_from` and `cache_to` to lists of
image references. You need to be logged in, and `cacheable` must stay off for the
image that writes to `cache_to`.

### Get reproducible layers

Files in the image keep the time at which they were created. Set
`reproducible_layers = true` to give them a fixed time, so that two separate builds
produce the same layers. A tool that compares file times, such as `make`, may then
decide differently in later instructions.

To check, build twice from scratch and compare:

```sh
struo build server_image --verify-reproducible
```

Buildx's own metadata files differ between builds, so look at which files the
report names.

## Build on a remote worker

Struo uses your current Buildx builder when it can export images. Otherwise it
creates one and leaves your selection alone. To build on another computer, set up a
[remote BuildKit builder](https://docs.docker.com/build/builders/drivers/remote/)
and put its name in `builder`, or in the `BUILDX_BUILDER` environment variable. Set
memory limits on that computer, because Struo's own limit doesn't reach it.

## Target kinds

- [`dockerfile_image`](/reference/prelude/dockerfile_image) builds a Dockerfile.
- [`oci_layer`](/reference/prelude/oci_layer),
  [`oci_image`](/reference/prelude/oci_image), and
  [`oci_index`](/reference/prelude/oci_index) build images without Docker.
- [`oci_pull`](/reference/prelude/oci_pull) and
  [`oci_import`](/reference/prelude/oci_import) bring in existing images.
- [`oci_load`](/reference/prelude/oci_load) and
  [`oci_push`](/reference/prelude/oci_push) load and publish them.

## Next steps

- [Go](/guide/graph/go) or [Rust](/guide/graph/rust): build the program that goes
  in your image.
- [Use Struo in CI](/guide/ci): build and publish images from CI.
- [Remote Execution](/guide/infrastructure/remote-execution): run other build steps
  on another computer.
