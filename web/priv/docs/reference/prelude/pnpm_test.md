# `pnpm_test`

Runs one package's `test` script against graph-owned dependencies and records
one normalized suite result. Struo caches the result and log. The script is
the unit of execution: individual test cases cannot be listed or filtered.

Tests do not implicitly run builds. Set `test_builds` on the parent
[`pnpm_workspace`](/docs/reference/prelude/pnpm_workspace) when a test needs a
generated product. The `test` capability exposes the `default`, `test_results`,
and `logs` output groups.
