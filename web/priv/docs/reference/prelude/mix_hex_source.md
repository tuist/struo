# `mix_hex_source`

A `mix_hex_source` downloads one Hex package, checks it, and unpacks it.
[`mix_dependencies`](/reference/prelude/mix_dependencies) creates one for each package it
selects, and the [`mix_package`](/reference/prelude/mix_package) that compiles the package
depends on it. You don't declare it yourself.

Print a starter that declares one of each kind in this group:

```sh
struo query example mix_hex_source mix-acquisition-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `urls` | list&lt;string&gt; | yes |  | Addresses of the package archive |
| `package` | string | yes |  | Hex package name |
| `version` | string | yes |  | Package version |
| `checksum` | string | yes |  | Inner checksum from `mix.lock` |
| `outer_checksum` | string | yes |  | SHA-256 of the archive |

## Providers and verbs

The target emits `mix_source`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
