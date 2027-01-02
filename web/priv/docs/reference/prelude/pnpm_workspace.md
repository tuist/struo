# `pnpm_workspace`

A `pnpm_workspace` turns the `build` and `test` scripts of a pnpm workspace into targets. Struo
creates it when it finds a `pnpm-workspace.yaml`. Declare one yourself when a build makes files
that should be cached, or when one script needs another.

## Example

```starlark
pnpm_workspace(
    name = "pnpm",
    build_outputs = {
        "consumer": ["packages/consumer/out.txt"],
        "provider": ["packages/provider/out.txt", "packages/provider/cli.cjs"],
    },
    test_builds = {"consumer": ["provider__build"]},
)
```

Here the tests of `consumer` need the files that `provider` builds. Running scripts needs a
supported pnpm lockfile, but no `pnpm install`.

Print the complete starter, with its source files:

```sh
struo query example pnpm_workspace pnpm-workspace
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `build_outputs` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Files each package's build makes, by package name, relative to the workspace root |
| `build_deps` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | More targets each package's build needs, by package name |
| `test_builds` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | Builds each package's tests need, by package name |
| `data` | list&lt;string&gt; | no | `[]` | Patterns of more input files, relative to the workspace root |
| `resolver_inputs` | list&lt;string&gt; | no | `["package.json","pnpm-workspace.yaml","pnpm-lock.yaml"]` | Files Struo reads to find the packages and their dependencies |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_build` | The build scripts Struo finds. Struo fills this in |

## Providers and verbs

The target emits no providers.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Which scripts run

Struo reads `pnpm-workspace.yaml` and the packages' `package.json` files, and skips empty
scripts. You can list the targets without installing anything. Building this target runs every
[`pnpm_build`](/reference/prelude/pnpm_build). `struo test` without a target name runs every
[`pnpm_test`](/reference/prelude/pnpm_test).

See [JavaScript workspace builds](/reference/modules/helpers#javascript-workspace-builds) for a larger
example.
