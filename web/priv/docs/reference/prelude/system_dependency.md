# `system_dependency`

Provides a pinned system tool or library to the targets that depend on it.
Struo downloads it once, checks it against its pin, and restores it from the
cache afterwards. Nothing is installed on the host.

See the [system dependencies guide](/guide/graph/system-dependencies/) for
scripts, Cargo, Xcode and Starlark examples.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `package` | string | no |  | Versioned package name: `musl-1.2.5-x86_64-linux`, `publicsuffix-list-2024-10-25`, `rust-1.82.0`, or `rust` to follow `rust-toolchain.toml`. Omit `srcs` for a named package |
| `binary_caches` | list&lt;string&gt; | no | `https://cache.nixos.org` | Ordered binary cache URLs to download from |
| `derivation` | string | no |  | Exact derivation path in a frozen store export, for a package built from source on a remote worker instead of downloaded |
| `store_output` | string | no |  | Exact store path to use: the output to publish from a source build, or the package to select when `srcs` describes several |
| `system` | string | no |  | Platform for a source build, such as `x86_64-linux`. Must match the selected worker |

None of these attributes are configurable by platform select.

## Providers and verbs

Providers: `artifact`.

- `build`: `default`, `artifact`.

Consumers receive the package as an artifact root. A script names it with
`# struo tool`, and Cargo and Xcode targets name it in `bind`.

## Custom packages

Omit `package` and list the package's binary-cache `.narinfo` in `srcs`. When
the package references other store paths, list theirs too. On Linux, scripts
and Cargo build scripts then see all of them under `/nix/store` while they
run. Packages with references do not run on macOS. See
[use your own dependency](/guide/graph/system-dependencies/#use-your-own-dependency).
