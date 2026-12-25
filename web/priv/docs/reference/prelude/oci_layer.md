# `oci_layer`

Packages native executables and source files into a deterministic Open Container
Initiative filesystem layer. Use it when you control the files in an image and
do not need a Dockerfile or a package-installation step.

## Inputs and configuration

Declare source files with `srcs`. The `programs` dependency role accepts
`struo_executable` providers and places their executables in `program_dir`,
which defaults to `/usr/local/bin`. Source and runtime data use `data_dir`,
which defaults to `/app`.

A tool from [`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release) keeps its files together in
`data_dir`, in a directory named after its target. `program_dir` gets a link to each of
its `executables`. Every file of the tool gets `program_mode`. The layer holds the file
for the platform that runs the build, so an image for another platform needs a build there.

Alternatively, set `archive` to a package-relative uncompressed tar layer.
`compress` accepts `none` (the default) or `gzip`. The `symlinks` map adds links
from container paths to their destinations. File modes, owner and group IDs,
and modification times are explicit so archive metadata does not depend on
the host. Set `os`, `architecture`, and `variant` when a prebuilt layer needs
to constrain the image platform.

## Composition and outputs

The target emits `oci_layer`. Its `build` verb exposes `blob` and `sha256`.
Connect it to the `layers` role of [`oci_image`](/reference/prelude/oci_image).
Layer order determines which files are visible in the final filesystem.

Inspect the complete contract and fetch a starter:

```sh
struo query schema oci_layer
struo query example oci_layer oci-image-minimal
```

Continue with [Container Images](/guide/graph/containers) for an executable,
layer, and image built together.
