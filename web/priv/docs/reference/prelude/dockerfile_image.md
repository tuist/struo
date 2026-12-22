# `dockerfile_image`

Builds an existing Dockerfile and exports a Docker or Open Container Initiative
image archive. Use it when the Dockerfile is the project contract, especially
when building from a base distribution or installing packages.

## Execution modes

`execution_mode` accepts `auto` (the default), `instructions`, or `buildkit`.
In automatic mode, Struo translates supported instructions into independently
declared snapshot actions and falls back to BuildKit when required. Explicit
instruction mode rejects unsupported instructions instead of falling back.

Struo loads Dockerfile instructions, declared dependencies and context inputs
without running Docker or Buildx. Metadata queries do not acquire base-image
configuration, so they cannot resolve inherited ONBUILD triggers or image-defined
environment values. An unresolved copy source keeps the full context as inputs.

Instruction translation rejects extended `FROM` substitutions such as
`${BASE:-scratch}` and base references it cannot resolve from global `ARG` values.
When building instruction snapshots, Struo checks acquired base configuration for
ONBUILD triggers. Direct bases must use a single-image manifest's
`name@sha256:<digest>` reference, not a multi-platform index or manifest list, and an
explicit literal platform, either `FROM --platform=...` or the target's `platform`.
Struo checks the manifest type with `crane manifest`, acquires the configuration
with `crane config --platform` for that digest
and checks its operating system, architecture and requested variant. A local tag
inspection cannot establish what a remote builder will consume. Mutable tags,
implicit or dynamic platforms, and unavailable, malformed or mismatched
configuration produce `dockerfile_base_config_unknown`, including in automatic
mode, before Struo declares snapshots. Set `execution_mode = "buildkit"` to
choose whole-image execution when these requirements cannot be met.

On an explicit target, set `dockerfile` (default `Dockerfile`) and `context`
(default `.`), both relative to the target's package. A discovered target uses
the Dockerfile's directory unless [Compose or Bake declares its context](/guide/graph/containers). Use
`format` to select `docker` or `oci`, `platform` for the destination, and
`target` to select a build stage. `build_args`, labels, annotations, and tags
configure the image. The next section lists the network, base image, and cache
settings.

Native Dockerfile discovery uses literal Compose or Bake paths as context hints;
it does not import their service/task graphs or build settings. Dynamic paths,
inherited declarations, inline recipes and matrix declarations produce
`dockerfile_context_unsupported` during context analysis. An unsupported hint
anywhere in the searched workspace blocks inference because Struo cannot safely
associate it with a recipe. Declare explicit `dockerfile` and `context` paths to
choose the intended inputs without evaluating those hints.

## Network, base image, and cache settings

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `network` | string | no | `default` | Network for `RUN` instructions: `default`, `none`, or `host` |
| `pull` | bool | no | `true` | Check registries for newer base images before building |
| `context_names` | map&lt;string, string&gt; | no | `{}` | Target label of an `images` or `programs` dependency to the name the Dockerfile uses for it. The default is the last part of the label. A registry reference such as `alpine:3.23` replaces that image wherever the Dockerfile mentions it |
| `cacheable` | bool | no | `false` | Save the build result in the Struo cache. Requires `pull = false`, an explicit `platform`, and base images pinned by digest. In `buildkit` mode it also requires a `docker-container` or remote `builder` |
| `cache_from` | list&lt;string&gt; | no | `[]` | Registry image references to read BuildKit layer caches from, such as `registry.example.com/app:cache` |
| `cache_to` | list&lt;string&gt; | no | `[]` | Registry image references to write BuildKit layer caches to. Cannot be combined with `cacheable = true` |
| `export_cache` | bool | no | `false` | Save the image's layers so that other `dockerfile_image` targets can reuse them by listing this target in `caches` |
| `reproducible_layers` | bool | no | `false` | In instruction mode, set file times in each layer to `source_date_epoch`, so separate builds produce identical layers. Later instructions see those times, which can affect tools that compare them |
| `source_date_epoch` | int | no | `0` | Unix timestamp for the image creation time and, in whole-file builds, for file times in the layers. Set it here, because `SOURCE_DATE_EPOCH` in `build_args` is an error |

`cache_to`, `export_cache`, and `caches` dependencies need a whole-file build.
With any of them, `auto` builds the whole file with BuildKit and `instructions`
fails.

## Dependencies and outputs

The `images` role accepts `container_image` providers as named contexts;
`programs` accepts native `struo_executable` providers. `caches` accepts
`dockerfile_image` targets that export declared layer caches.

The `build` verb exposes `archive`, `metadata`, `layer_cache`, `layout`,
and `plan`. The `lint` verb exposes `sarif` and normalized `results`.

```sh
struo query schema dockerfile_image
struo query example dockerfile_image dockerfile-image-instructions
```

Read [Container Images](/guide/graph/containers) before choosing a mode. It
explains prerequisites, instruction coverage, fallback behavior, and cache
policy. Use [`oci_image`](/reference/prelude/oci_image) instead when typed
layers can describe the complete image without a Dockerfile.
