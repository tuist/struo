# `javascript_berry_package`

A `javascript_berry_package` downloads one npm package and stores it as the ZIP that Yarn 4 keeps in
its cache. [`javascript_dependencies`](/reference/prelude/javascript_dependencies) creates these
targets when it updates a Yarn 4 lockfile. You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example javascript_berry_package javascript-resolution-berry
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `name` | string | yes |  | Package name. In `struo.star`, `name` is the name of the target, so this goes in `attrs = {"name": ...}` |
| `version` | string | yes |  | Package version |
| `url` | string | yes |  | URL of the archive |
| `integrity` | string | yes |  | Checksum of the archive, in the `sha512-...` form that npm uses |
| `locator` | string | yes |  | Name Yarn uses for the package, such as `is-number@npm:6.0.0` |
| `berry_yarn` | string | yes |  | JavaScript file of an installed Yarn 4.19.0, from the setting of the same name on `javascript_dependencies` |

## Providers and verbs

The target emits `javascript_package` and `javascript_resolution`. Its verb is `build`, with the
`default` output group.

Struo checks the archive before it converts it, then computes the checksum and the file name that Yarn
uses. The ZIP isn't compressed. When the lockfile already has a checksum for the package, both have to
agree. See [Yarn 4 lockfiles](/reference/prelude/javascript_dependencies#yarn-4) for the versions that
work.
