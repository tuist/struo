# `react_native_dependencies`

A `react_native_dependencies` downloads the JavaScript packages in a project's lockfile and lays
them out for Metro, Codegen, autolinking, and the native app targets, which list it in `deps`.
Struo does this itself and never starts the package manager. Declare one per app.

## Example

```starlark
react_native_dependencies(
    name = "Dependencies",
    lockfile = "pnpm-lock.yaml",
    modules_snapshot = "react-native-modules.json",
    resolver_inputs = ["package.json", "pnpm-lock.yaml", "react-native-modules.json"],
)

javascript_build(
    name = "Library",
    deps = ["Dependencies"],
    srcs = ["package.json", "src/**/*"],
    script = "build",
    outputs = ["lib"],
)
```

Print the complete starter, with its source files:

```sh
struo query example react_native_dependencies react-native-application-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `member` | string | no | empty | Directory of a workspace member. Empty selects the root |
| `package_json` | string | no | `package.json` | Only the root manifest is supported |
| `package_manager` | string | no | `auto` | `auto`, `npm`, `pnpm`, `yarn`, or `bun`. It must match the lockfile |
| `lockfile` | string | no | detected | Lockfile beside the root manifest |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Files Struo reads to resolve the packages: the root manifest, the lockfile, and the modules file |
| `modules_snapshot` | string | no |  | JSON file with the native modules, as [`react_native_autolinking`](/reference/prelude/react_native_autolinking) writes it |

Struo rejects attributes that would configure an installer: `allow_network`, `install_args`,
`package_manager_executable`, `package_manager_files`, `npmrc`, and `node`. Set registry
mappings in the root `.npmrc`. Struo sets the attributes whose names start with `_`. Don't write
them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `react_native_module`, `javascript_dependency_set` | The native modules and the root package layout. Struo fills this in |

## Providers and verbs

The target emits `javascript_dependency_set` and `react_native_dependency_set`.

| Verb | Output groups |
| --- | --- |
| `build` | `node_modules` |

## Supported lockfiles

| Package manager | Supported lock |
| --- | --- |
| npm | `package-lock.json` versions 2 and 3 |
| pnpm | `pnpm-lock.yaml` version 9 |
| Yarn Classic | `yarn.lock` version 1 |
| Yarn Berry | `yarn.lock` with committed supported cache archives and the `node-modules` linker |
| Bun | Text `bun.lock` |

Packages are selected and laid out as
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) does. Each package is
its own download, checked against the lockfile. Commands are relative links, not pnpm's
checkout-specific shims, and installer state files and caches are left out.

Loading fails when the lockfile contains something Struo cannot reproduce: patched packages,
local directory and Git sources, private registries that need a login, unsupported peer
policies, or hoisting extensions. Struo does not fall back to an installer. Replace the
dependency with a published package, or keep installing that workspace with its package manager.

## Workspaces

`member` selects whose packages this target provides. Consumers do not download the packages of
other members. List the source files of sibling packages in this target's `srcs` or in the
consumer's `srcs`, and Struo places them over the package layout. Two targets can select
different members, because generated target names include the target's own name.

## Lifecycle scripts

Dependency `preinstall`, `install` and `postinstall` scripts run only when the package manager's
own settings approve them. They run in dependency order, and Struo runs them again instead of
caching them. See
[dependency lifecycle builds](/reference/prelude/javascript_dependencies/#dependency-lifecycle-builds)
for the settings each package manager supports.

Loading fails when the root or a workspace package declares its own install or `prepare` script,
or has a `binding.gyp` that would start an implicit node-gyp build. Declare that work as a
separate target.

## Update the lockfile

This target never changes the lockfile. Update it with your package manager, or use
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) in update mode and apply
its proposal with `struo edit sources`. Updating JavaScript dependencies does not update
CocoaPods or Gradle locks.

This target covers only JavaScript. Declare the apps with
[`react_native_apple_application`](/reference/prelude/react_native_apple_application) and
[`react_native_android_application`](/reference/prelude/react_native_android_application).
