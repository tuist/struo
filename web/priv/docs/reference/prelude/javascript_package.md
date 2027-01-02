# `javascript_package`

A `javascript_package` downloads one JavaScript package and checks it against the lockfile.
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) creates one for each package.
You don't declare them yourself. Your targets depend on a
[`node_modules` target](/reference/prelude/javascript_node_modules) instead.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_package javascript-dependencies-pnpm
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package_name` | string | yes |  | Package name |
| `version` | string | yes |  | Version in the lockfile |
| `url` | string | yes |  | URL of the archive, or the path of a ZIP in a committed Yarn cache |
| `integrity` | string | yes |  | Checksum in the lockfile, such as `sha512-...`, or `sha512:<hex>` for a Yarn cache |
| `strip_components` | int | no | `1` | Leading directories to remove from the paths in the archive |

## Providers and verbs

The target emits `javascript_package`, the directory with the package. Its verb is `build`, with the
`default` output group. Struo restores the directory from the cache without contacting the registry.

See [JavaScript workspace builds](/reference/modules/helpers#javascript-workspace-builds) for the supported
lockfiles.
