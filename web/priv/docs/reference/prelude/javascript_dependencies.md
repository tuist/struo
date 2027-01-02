# `javascript_dependencies`

A `javascript_dependencies` target installs the packages of a JavaScript project from its lockfile,
without running npm, pnpm, Yarn, or Bun. Declare one beside the `package.json` that has the lockfile,
so that [`javascript_build`](/reference/prelude/javascript_build) targets can use the packages. For
React Native, use [`react_native_dependencies`](/reference/prelude/react_native_dependencies), which
also finds React Native and Hermes.

## Example

```starlark
javascript_dependencies(name = "dependencies")
```

It creates one target for each package and a `node_modules` target for each member of the workspace.
The one for the root is named `node_modules`. List the others with `struo query targets`. Depend on
the one you need, because building `dependencies` itself waits for the packages of every member.

Print a complete starter, with its source files:

```sh
struo query example javascript_dependencies javascript-locked-package
struo query example javascript_dependencies javascript-dependencies-pnpm
struo query example javascript_dependencies javascript-resolution-pnpm
struo query example javascript_dependencies javascript-resolution-yarn
struo query example javascript_dependencies javascript-resolution-npm
struo query example javascript_dependencies javascript-resolution-bun
struo query example javascript_dependencies javascript-resolution-berry
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `lockfile` | string | no | the one it finds | Path of the lockfile, relative to the package. Set it when there is more than one |
| `resolution` | string | no | `frozen` | `frozen` installs what the lockfile says. `update` chooses versions and [proposes a lockfile](#update-the-lockfile) |
| `metadata_generation` | string | no | empty | Required with `update`. Change this value to ask the registry again instead of reusing saved answers |
| `berry_yarn` | string | no | empty | JavaScript file of an installed Yarn 4.19.0. Required to update a Yarn 4 lockfile |
| `resolver_inputs` | list&lt;string&gt; | no | `package.json`, the lockfiles, and the configuration files of each package manager | Files to read at the root. Struo finds the manifests of workspace members itself |

The settings of an installer, `allow_network`, `install_args`, `package_manager`,
`package_manager_executable`, `package_manager_files`, `package_json`, `npmrc`, and `node`, fail with
`javascript.native_install_attribute`. Use the `package.json`, the lockfile, and the package manager's
own configuration files instead. Choose Node.js on the `javascript_build` target.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_dependency_set`, `javascript_resolution` | Set by Struo to the `node_modules` targets and the proposed lockfile |

## Providers and verbs

The target emits no providers, so other targets depend on a `node_modules` target and not on this one.
Its verb is `build`, with the `default` output group.

## Supported lockfiles

| Package manager | Versions of the lockfile |
| --- | --- |
| pnpm | 9 |
| npm | 2 and 3 |
| Yarn Classic | 1 |
| Yarn 2 and later ("Berry") | metadata 6, 8, and 10 |
| Bun | text versions 1 and 2 |

Struo reads the manifests, workspace patterns, and lockfile itself. Something it doesn't support fails
with a diagnostic. Dependencies on a local directory or a Git repository aren't supported. An archive
with a checksum can have a relative `file:` URL beside the manifest. Yarn Classic's
`workspaces.nohoist` isn't supported.

### Yarn 4

Yarn 2 and later need a committed cache and the `node-modules` or `pnpm` linker. `nmHoistingLimits`
has to be `none` and `nmSelfReferences` has to be `true`, also in the `installConfig` of each package.
Anything else fails with `javascript.yarn_layout`.

A package can be limited to one `os` and one `cpu`, joined by `&`. Other conditions fail with
`javascript.yarn_conditions`, and a condition on the C library fails with `javascript.libc`.

Struo writes `node_modules/.yarn-state.yml`, so that Yarn finds the commands of packages. When your
script runs Yarn, list `yarn.lock` and a `.yarnrc.yml` without credentials in `srcs`. Struo creates
`.yarn/install-state.gz` itself. Both linkers give a `node_modules` directory.

### Configuration files

With pnpm, scripts see the `pnpm-workspace.yaml` and `.npmrc` of the root, so settings such as
`enablePrePostScripts: false` apply. They have to be regular files in the package and not symbolic
links. Changing them builds again.

A registry or proxy URL in these files, or in Yarn's configuration, has to be valid, even when the
package manager itself would accept it. Don't put secrets in these files, not even in comments. Struo
looks for credentials there, but it can't find all of them.

## Dependency lifecycle builds

Some packages run `preinstall`, `install`, or `postinstall` scripts, for example to compile native
code. Struo runs the ones you approved, in
[`javascript_package_build`](/reference/prelude/javascript_package_build) targets. Each package waits
only for the packages it depends on, and packages that depend on each other run one after another in
a fixed order.

Scripts run without network access. They can read the original workspace and write only to a private
directory. When your computer can't enforce that, the build fails. Struo runs approved scripts again
each time, because they can call any program on the computer. Everything else is cached.

### Approve scripts

| Package manager | Which scripts run |
| --- | --- |
| npm, Yarn Classic | All, unless `ignore-scripts` is set in the root `.npmrc`, or for Yarn in `.yarnrc` |
| Yarn 2 and later | Those that `enableScripts` and `dependenciesMeta.built` in the root allow |
| pnpm | Those in `onlyBuiltDependencies` or `allowBuilds`, and none in `neverBuiltDependencies`. Versions have to be exact |
| Bun | Those in `trustedDependencies`. It has to be set when a package has scripts. `install.ignoreScripts` in `bunfig.toml` turns them off |

A setting that turns scripts off wins over an approval.

For pnpm, set `packageManager` in `package.json`, because pnpm 9 runs all scripts by default and pnpm
10 runs none. These settings depend on the file they are in:

| Setting | Where Struo reads it |
| --- | --- |
| `onlyBuiltDependencies`, `allowBuilds` | `pnpm-workspace.yaml`, or `pnpm` in `package.json`. Not `.npmrc` |
| `neverBuiltDependencies` | `pnpm` in `package.json`, or with `pnpm@10.34.9` also `pnpm-workspace.yaml`. `[]` allows every script, and a missing or null value keeps pnpm's default |
| `ignore-scripts`, `ignore-dep-scripts` | `.npmrc` |
| `ignoreScripts`, `ignoreDepScripts` | `pnpm-workspace.yaml`, with `pnpm@10.34.9` only. They win over `.npmrc` |

Other versions of pnpm fail when `pnpm-workspace.yaml` has one of the settings that need 10.34.9.
Approvals in separate files and `dangerouslyAllowAllBuilds` aren't supported.

### Scripts that aren't supported

Install and prepare scripts of your own packages fail with `javascript.lifecycle_scripts`, also when
scripts are turned off. That covers `preprepare` and `postprepare` in the root of npm and Bun projects
and in any member of a pnpm workspace, and `pnpm:devPreinstall` in the root of a pnpm project.

A package with a `binding.gyp` makes npm run `node-gyp` by itself. Struo fails with
`javascript.implicit_node_gyp` before it runs any script of that target. With npm, `gypfile: false` in
the package turns this off. Packages whose scripts are turned off are skipped.

### What scripts see

Source files of linked workspace packages count as inputs, and changing them runs the script again.
Other members, existing `node_modules` directories, and files with credentials aren't copied. Symbolic
links in sources aren't followed. A link that a script creates has to be relative and stay inside its
package. One `javascript_dependencies` target can copy at most 100,000 files and directories for its
scripts.

## Update the lockfile

With `resolution = "update"`, Struo chooses versions from the registry and proposes a lockfile. It
doesn't need an existing one. This is experimental.

```starlark
javascript_dependencies(
    name = "dependencies",
    lockfile = "pnpm-lock.yaml",
    resolution = "update",
    metadata_generation = "refresh-1",
)
```

Build it, review the proposal in `js.lockfile`, and apply it with
[`struo edit sources`](/reference/cli/edit/sources):

```sh
struo build dependencies
struo edit sources --file .struo/out/js.lockfile/source-proposal.json --outputs .struo/out/js.lockfile
```

Nothing changes your lockfile before that. The proposal applies only while your manifests,
configuration, and workspace directories are the ones it was made from. Each member can build as soon
as its own packages are chosen.

The cache has to support [retained answers](/reference/infrastructure/cache#retained-answers). The local
cache, a shared directory, and Tuist do. Many HTTP caches don't.

Each package manager has its own rules:

| Package manager | `lockfile` | What to know |
| --- | --- | --- |
| pnpm | `pnpm-lock.yaml` | |
| npm | `package-lock.json` | Writes version 3. New packages are nested and not hoisted |
| Yarn Classic | `yarn.lock` | Members are linked by a matching version range, and not with `workspace:` |
| Yarn 4 | `yarn.lock` | Needs `packageManager: "yarn@4.19.0"`, `compressionLevel: 0`, and `berry_yarn`. Writes metadata 10. Struo uses Yarn only to make the files of its cache |
| Bun | `bun.lock` | Keeps version 1 or 2. New packages are nested. Exact prereleases and tags work, and prerelease ranges don't |

Versions in your lockfile that still fit are kept. If the registry no longer has a version that
`yarn.lock` names, updating fails. The existing lockfile still works without `update`.

Updating fails for a project that uses one of these:

- All: patches, sources other than a public registry, and install scripts.
- pnpm: hook files, `autoInstallPeers` turned off, `linkWorkspacePackages` or
  `preferWorkspacePackages` turned on, and other settings for peers and links. A hook added after the
  update also stops you from applying it.
- npm: peer dependencies, `overrides`, `acceptDependencies`, `devEngines`, and bundled packages.
- Yarn Classic: peer dependencies that depend on where they are used, `resolutions`, flat mode,
  `nohoist`, and Yarn configuration files.
- Yarn 4: peer dependencies, platform conditions, package extensions, and installation overrides.
- Bun: peer dependencies, bundled packages, overrides, package extensions, catalogs, one package in
  several dependency classes, and installation settings in `bunfig.toml`.

See [JavaScript workspace builds](/reference/modules/helpers#javascript-workspace-builds) for the layout of
`node_modules` and for what is cached.
