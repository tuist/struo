# `javascript_build`

A `javascript_build` runs a script of a `package.json`, or an installed command such as `expo`, and
keeps the files it produces. Declare one for each package you build. It needs a target that installs
the packages: [`javascript_dependencies`](/reference/prelude/javascript_dependencies), or
[`react_native_dependencies`](/reference/prelude/react_native_dependencies) for an application with
React Native and Hermes.

## Example

```starlark
javascript_dependencies(name = "dependencies")

javascript_build(
    name = "Library",
    srcs = ["src/**/*", "tsconfig*.json", "scripts/**/*"],
    deps = ["./node_modules"],
    script = "prepack",
    outputs = ["lib"],
)
```

`javascript_dependencies` creates the `node_modules` target. Run `struo build Library` to build the
package. Building the dependencies alone doesn't.

Print a complete starter, with its source files:

```sh
struo query example javascript_build javascript-locked-package
struo query example javascript_build react-native-application-minimal
```

The React Native starter needs Node.js and its package manager for the library, and Xcode or the
Android SDK for the applications.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `script` | string | no | empty | Script of the `package.json`, run with the package manager's `run` command |
| `command` | string | no | empty | Installed command, such as `expo`, run with `npm exec --no --`, `pnpm exec`, or `run` for Yarn and Bun. npm never downloads a command that the lockfile didn't install |
| `outputs` | list&lt;string&gt; | yes |  | Files and directories the script produces, relative to the directory with the lockfile and not to `package_dir`. They have to be inside that directory and can't be the directory itself |
| `package_dir` | string | no | `.` | Directory to run in, relative to the directory with the lockfile, also when this target is declared in another directory |
| `args` | list&lt;string&gt; | no | `[]` | Arguments for the script or command. npm gets them after `--` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables. Don't put secrets here |
| `node` | string | no | `node` | Node.js to run with |
| `data` | list&lt;string&gt; | no | `[]` | More files the script reads, such as configuration. They are copied like `srcs` |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Patterns to leave out of `srcs` and `data`, relative to the package |
| `ignore_source_symlinks` | bool | no | `false` | Skip symbolic links that `srcs` and `data` match, instead of copying the files they point to |
| `export_products` | bool | no | `false` | Let other `javascript_build` targets list this one in `deps` and find its `outputs` at the same paths. Both have to use the same installation, and their `outputs` can't overlap |

Set exactly one of `script` and `command`.

With pnpm, Struo sets `pnpm_config_verify_deps_before_run` and `npm_config_verify_deps_before_run` to
`false`, because the packages are already installed. Set them in `env` to change that.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `javascript_dependency_set`, `javascript_build` | Exactly one installation, and builds with `export_products = True` whose files this one needs |

For the root package, use the `node_modules` target. For a member of a workspace, use its own, such as
`packages+library.node_modules`. In a pnpm package without a `pnpm-workspace.yaml`, Struo ignores a
workspace in a directory above it.

## Providers and verbs

The target emits `javascript_build`. Its verb is `build`, with the `default` and `products` output
groups. Only the files in `outputs` are available to other targets.

## How the script runs

Struo copies the installation into a private directory, puts `srcs` and `data` over it at their
original paths, and runs the script there. List every source and configuration file the script reads.
Links between packages of the workspace still work, and a script can't change the shared installation.

On Linux and macOS, each run gets an empty temporary directory, so tools such as Metro don't share
files between builds. Setting `TMPDIR`, `TEMP`, or `TMP` in `env` turns that off. Files can stay behind
when a run is killed. On Windows, the temporary directory is the usual one.

Struo reuses the outputs until a source, a dependency, an argument, a variable, or the version of
Node.js or the package manager changes. The script has to produce the same files every time. An Expo
export builds JavaScript and assets, not an app. See
[library builds and Expo exports](/guide/graph/react-native) for builds with Hermes and for native
projects.
