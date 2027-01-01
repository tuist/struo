# `mix_hex_metadata`

A `mix_hex_metadata` fetches one package's signed record from a Hex registry: its versions,
checksums, and the requirements of each version.
[`mix_dependencies`](/reference/prelude/mix_dependencies) creates it while it selects versions.
You don't declare it yourself.

Print a starter that declares one of each kind in this group:

```sh
struo query example mix_hex_metadata mix-acquisition-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | yes |  | Hex package name |
| `url` | string | yes |  | Address of the registry |
| `public_key` | string | yes |  | Public key that the record's signature is checked with |
| `offline` | bool | no | `false` | Use only a kept response, and fail when there is none |
| `refresh_identity` | string | no | `initial` | Change it to fetch the record again instead of reusing the kept response |

## Providers and verbs

The target emits `mix_metadata`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## Details

Struo keeps the response, which can be at most 16 MiB. A separate cached action checks its
signature and origin without the network. This target never chooses a version.
