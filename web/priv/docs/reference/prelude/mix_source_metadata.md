# `mix_source_metadata`

A `mix_source_metadata` evaluates the `mix.exs` of a project, path dependency, or Git dependency
and reports its version and the dependencies it declares.
[`mix_dependencies`](/reference/prelude/mix_dependencies) creates it while it resolves. You
don't declare it yourself.

Print a starter that declares one of each kind in this group:

```sh
struo query example mix_source_metadata mix-acquisition-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `source_root` | string | yes |  | Directory of the project. All its files are inputs, apart from generated ones |
| `mix_env` | string | no | `prod` | Mix environment to evaluate in |
| `mix_target` | string | no | `host` | Mix target to evaluate for |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the evaluation, part of the cache key |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Package-relative globs that test selection leaves out of `srcs`, such as the dependency's own build and `node_modules` directories |

Struo sets the attributes whose names start with `_`. Don't write them.

## Providers and verbs

The target emits `mix_metadata` and `mix_source`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## Details

Evaluation runs with read-only access to the project and no network, and is never cached. It
chooses no versions and fetches no dependencies. For a Git dependency, Struo first fetches the
exact commit.
