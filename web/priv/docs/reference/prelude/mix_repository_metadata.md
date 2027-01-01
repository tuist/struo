# `mix_repository_metadata`

A `mix_repository_metadata` reads this computer's Hex repository settings before packages are
downloaded. [`mix_dependencies`](/reference/prelude/mix_dependencies) creates it only when it
needs something from Hex or has to look up a Git source. Unused lock entries do not trigger it.
You don't declare it yourself, and it has no attributes.

Print a starter that declares one of each kind in this group:

```sh
struo query example mix_repository_metadata mix-acquisition-minimal
```

## Providers and verbs

The target emits no providers.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
