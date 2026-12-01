# `pnpm_build`

Runs one package's `build` script against graph-owned dependencies staged from
the pnpm lockfile. The action caches the products declared in the parent
[`pnpm_workspace`](/docs/reference/prelude/pnpm_workspace) target's
`build_outputs` map. Products are restored under the target output directory,
not into the source checkout, and are staged for dependent actions.

The `build` capability exposes the `default` and `products` output groups.
