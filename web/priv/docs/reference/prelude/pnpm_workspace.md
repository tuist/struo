# `pnpm_workspace`

Discovers the nonempty `build` and `test` scripts of a plain pnpm workspace
from `pnpm-workspace.yaml` and its package manifests. Querying those scripts
does not require an install. Running them requires a supported pnpm lockfile.

| Attribute | Type | Purpose |
| --- | --- | --- |
| `build_outputs` | map of package names to path lists | Workspace-relative products owned by each package build. |
| `build_deps` | map of package names to target ID lists | Additional build prerequisites. |
| `test_builds` | map of package names to target ID lists | Builds whose products a package test consumes. |
| `data` | list of strings | Additional workspace-relative input globs. |

The seed's `build` capability selects the generated
[`pnpm_build`](/docs/reference/prelude/pnpm_build) targets. Targetless `struo test`
selects the generated [`pnpm_test`](/docs/reference/prelude/pnpm_test) targets.
See [JavaScript workspace builds](/docs/reference/modules#javascript-workspace-builds)
for an example configuration.
