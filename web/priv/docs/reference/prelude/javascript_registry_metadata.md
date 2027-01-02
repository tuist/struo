# `javascript_registry_metadata`

A `javascript_registry_metadata` target holds what an npm registry answered about one package.
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) creates these targets when you
set `resolution = "update"`. You don't declare them yourself. It doesn't choose a version.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_registry_metadata javascript-resolution-pnpm
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL of the package in the registry |
| `generation` | string | yes |  | Identity of this lookup, from `metadata_generation` on `javascript_dependencies`. A new value asks the registry again |

## Providers and verbs

The target emits `javascript_resolution`. Its verb is `build`, with the `default` output group.

An answer can have 16 MiB. The cache has to support
[retained answers](/reference/infrastructure/cache#retained-answers), which many HTTP caches don't. Private
registries aren't supported.

See [JavaScript resolution callbacks](/reference/modules/helpers#javascript-resolution-callbacks) for the code
that reads the answers.
