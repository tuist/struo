---
title: Use whole Nixpkgs packages without installing Nix
date: 2026-12-21
---

`system_dependency` can now use a Linux package that needs other packages,
such as `protoc` with its shared libraries. List the package's binary-cache
`.narinfo` files in `srcs`, and scripts and Cargo build scripts can run it.
Until now only packages without any references worked.

Struo downloads the pieces in parallel and caches each one separately, so two
tools that share a C library fetch it once. They appear under `/nix/store` only
inside the action that uses them, and nothing is installed on the host. If a
`.narinfo` is missing, the error names it.

Pins now cover a package's uncompressed content. A cache can recompress a
package without breaking your build, and packages compressed with zstd work.
Target kinds get the same check through `download(extract = "nar")`.

See [use your own dependency](/docs/guide/graph/system-dependencies#use-your-own-dependency)
for a complete example.
