# `zig_package`

A `zig_package` is one locked Zig package, provided as a module.
[`zig_dependencies`](/reference/prelude/zig_dependencies) creates one for each package, and
queries show them. You don't usually declare it yourself.

Print a starter that creates some:

```sh
struo query example zig_package zig-binary-with-package
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `main` | string | yes |  | Root file of the public module |
| `import_name` | string | no |  | Name that targets use with `@import` |
| `import_names` | map&lt;string, string&gt; | no | `{}` | Other names for modules this package imports |
| `extra_srcs` | list&lt;string&gt; | no | `[]` | Additional package-relative source or data globs included in dependent compile input digests |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs included in provider metadata and dependent run inputs |
| `zigopts` | list&lt;string&gt; | no | `[]` | Additional flags added to this Zig module specification |
| `package_name` | string | yes |  | Name in the package's manifest, or its dependency name |
| `package_version` | string | no |  | Version in the package's manifest |
| `package_fingerprint` | string | no |  | Fingerprint in the package's manifest |
| `source_root` | string | yes |  | Directory with the package's source |
| `source_url` | string | no |  | URL in the manifest that names the package |
| `source_hash` | string | no |  | Content hash in the manifest that names the package |
| `source_path` | string | no |  | Local path in the manifest that names the package |
| `lazy` | bool | no | `false` | Whether the package is marked as lazy |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module` | The packages this one imports |
| `sources` | `artifact` | The fetched source. It must be ready before the module can be used |

## Providers and verbs

The target emits `zig_module`.

| Verb | Output groups |
| --- | --- |
| `build` | none |
| `metadata` | none |

`struo query affected-tests` uses `metadata` to find the files the target reads besides `srcs`.

The provider has the fields of [`zig_library`](/reference/prelude/zig_library) and the package's
identity. Like a library, the target compiles nothing itself and uses no network.

## When two packages are the same

Two packages are one module when they have the same verified hash. A package at a path inside a
fetched package is identified by that package's hash and the path. A source directory that you
maintain yourself is identified by its location, whatever hash its manifest claims.
