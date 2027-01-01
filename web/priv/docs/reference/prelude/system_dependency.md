# `system_dependency`

A `system_dependency` gives your targets a tool or library at a fixed version. Struo downloads
it once, checks it, and takes it from the cache afterwards. Nothing is installed on the
computer. Declare one for each tool or library that a target needs and the computer may not
have.

## Example

```starlark
system_dependency(
    name = "musl",
    package = "musl-1.2.5-x86_64-linux",
)
```

A script uses it with a `# struo tool` line, and Cargo and Xcode targets name it in `bind`.
[System dependencies](/guide/graph/system-dependencies/) has examples for scripts, Cargo, Xcode,
and Starlark. For a program that its project publishes, use
[`github_release`](/reference/prelude/github_release) or
[`http_release`](/reference/prelude/http_release).

Print the complete starter, with its source files:

```sh
struo query example system_dependency system-dependency-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | no |  | Versioned package name: `musl-1.2.5-x86_64-linux`, `publicsuffix-list-2024-10-25`, `rust-1.82.0`, or `rust` to follow `rust-toolchain.toml`. Omit `srcs` for a named package |
| `binary_caches` | list&lt;string&gt; | no | `https://cache.nixos.org` | Ordered binary cache URLs to download from |
| `derivation` | string | no |  | Exact derivation path in a frozen store export, for a package built from source on a remote worker instead of downloaded |
| `store_output` | string | no |  | Exact output path to publish from a source build |
| `system` | string | no |  | Platform for a source build, such as `x86_64-linux`. Must match the selected worker |

None of these attributes accept `select()`.

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `artifact` |

Consumers receive the package as a directory.
